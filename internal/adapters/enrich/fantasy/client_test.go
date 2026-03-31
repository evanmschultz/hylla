// Package fantasy provides tests for the Fantasy enrichment adapter.
package fantasy

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strings"
	"testing"
	"time"

	fantasyai "charm.land/fantasy"
	fantasyschema "charm.land/fantasy/schema"
	"github.com/evanmschultz/hylla/internal/core"
)

// stubProvider implements fantasy.Provider for tests.
type stubProvider struct {
	name  string
	model fantasyai.LanguageModel
}

// Name returns the provider name.
func (p stubProvider) Name() string {
	return p.name
}

// LanguageModel returns the configured language model.
func (p stubProvider) LanguageModel(_ context.Context, _ string) (fantasyai.LanguageModel, error) {
	if p.model == nil {
		return nil, errors.New("language model not configured")
	}
	return p.model, nil
}

// stubEmbeddingProvider implements fantasy.Provider and fantasy.EmbeddingProvider for tests.
type stubEmbeddingProvider struct {
	stubProvider
	embedModel fantasyai.EmbeddingModel
}

// EmbeddingModel returns the configured embedding model.
func (p stubEmbeddingProvider) EmbeddingModel(_ context.Context, _ string) (fantasyai.EmbeddingModel, error) {
	if p.embedModel == nil {
		return nil, errors.New("embedding model not configured")
	}
	return p.embedModel, nil
}

// stubLanguageModel implements fantasy.LanguageModel for tests.
type stubLanguageModel struct {
	provider     string
	model        string
	generateResp *fantasyai.Response
	generateErr  error
	generateFn   func(fantasyai.Call) (*fantasyai.Response, error)
	objectResp   *fantasyai.ObjectResponse
	objectErr    error
}

// Generate returns a canned response or error.
func (m stubLanguageModel) Generate(_ context.Context, call fantasyai.Call) (*fantasyai.Response, error) {
	if m.generateFn != nil {
		return m.generateFn(call)
	}
	if m.generateErr != nil {
		return nil, m.generateErr
	}
	return m.generateResp, nil
}

// Stream returns a nil stream for tests.
func (m stubLanguageModel) Stream(context.Context, fantasyai.Call) (fantasyai.StreamResponse, error) {
	return nil, nil
}

// GenerateObject returns a canned object response or error.
func (m stubLanguageModel) GenerateObject(_ context.Context, _ fantasyai.ObjectCall) (*fantasyai.ObjectResponse, error) {
	if m.objectErr != nil {
		return nil, m.objectErr
	}
	return m.objectResp, nil
}

// StreamObject returns a nil stream for tests.
func (m stubLanguageModel) StreamObject(context.Context, fantasyai.ObjectCall) (fantasyai.ObjectStreamResponse, error) {
	return nil, nil
}

// Provider returns the provider name.
func (m stubLanguageModel) Provider() string {
	return m.provider
}

// Model returns the model name.
func (m stubLanguageModel) Model() string {
	return m.model
}

// stubEmbeddingModel implements fantasy.EmbeddingModel for tests.
type stubEmbeddingModel struct {
	provider string
	model    string
	response *fantasyai.EmbeddingResponse
	err      error
}

// Embed returns a canned embedding response or error.
func (m stubEmbeddingModel) Embed(_ context.Context, _ fantasyai.EmbeddingCall) (*fantasyai.EmbeddingResponse, error) {
	if m.err != nil {
		return nil, m.err
	}
	return m.response, nil
}

// Provider returns the embedding provider name.
func (m stubEmbeddingModel) Provider() string {
	return m.provider
}

// Model returns the embedding model name.
func (m stubEmbeddingModel) Model() string {
	return m.model
}

// TestNewClient_NilProvider verifies nil provider handling.
func TestNewClient_NilProvider(t *testing.T) {
	t.Parallel()
	if _, err := NewClient(nil, nil, ""); err == nil {
		t.Fatalf("expected error for nil provider")
	}
}

// TestSummarize_NilClient verifies nil client handling.
func TestSummarize_NilClient(t *testing.T) {
	t.Parallel()
	var client *Client
	if _, err := client.Summarize(context.Background(), core.SummaryRequest{}); err == nil {
		t.Fatalf("expected error for nil client")
	}
}

// TestSummarize_NilProvider verifies nil provider handling.
func TestSummarize_NilProvider(t *testing.T) {
	t.Parallel()
	client := &Client{}
	if _, err := client.Summarize(context.Background(), core.SummaryRequest{}); err == nil {
		t.Fatalf("expected error for nil provider")
	}
}

// TestSummarize_NoSchema verifies text responses without schema.
func TestSummarize_NoSchema(t *testing.T) {
	t.Parallel()
	response := &fantasyai.Response{Content: fantasyai.ResponseContent{fantasyai.TextContent{Text: "hello"}}}
	model := stubLanguageModel{provider: "stub", model: "model-1", generateResp: response}
	client, err := NewClient(stubProvider{name: "stub", model: model}, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	result, err := client.Summarize(context.Background(), core.SummaryRequest{Prompt: "hi", Model: "model-1"})
	if err != nil {
		t.Fatalf("summarize: %v", err)
	}
	if result.Text != "hello" {
		t.Fatalf("expected summary text, got %q", result.Text)
	}
	if result.Model != "model-1" {
		t.Fatalf("expected model name, got %q", result.Model)
	}
}

// TestSummarize_NoSchema_MultiText verifies all text parts are preserved.
func TestSummarize_NoSchema_MultiText(t *testing.T) {
	t.Parallel()
	response := &fantasyai.Response{
		Content: fantasyai.ResponseContent{
			fantasyai.TextContent{Text: ""},
			fantasyai.TextContent{Text: "hello"},
			fantasyai.TextContent{Text: "world"},
		},
	}
	model := stubLanguageModel{provider: "stub", model: "model-1", generateResp: response}
	client, err := NewClient(stubProvider{name: "stub", model: model}, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	result, err := client.Summarize(context.Background(), core.SummaryRequest{Prompt: "hi", Model: "model-1"})
	if err != nil {
		t.Fatalf("summarize: %v", err)
	}
	if result.Text != "hello\nworld" {
		t.Fatalf("expected combined summary text, got %q", result.Text)
	}
}

// TestSummarize_NoSchema_EmptyText verifies empty text responses return an error.
func TestSummarize_NoSchema_EmptyText(t *testing.T) {
	t.Parallel()
	response := &fantasyai.Response{
		Content: fantasyai.ResponseContent{
			fantasyai.ReasoningContent{Text: "thinking"},
		},
	}
	model := stubLanguageModel{provider: "stub", model: "model-1", generateResp: response}
	client, err := NewClient(stubProvider{name: "stub", model: model}, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	if _, err := client.Summarize(context.Background(), core.SummaryRequest{Prompt: "hi", Model: "model-1"}); err == nil {
		t.Fatalf("expected empty text error")
	}
}

// TestSummarize_LanguageModelError verifies language model errors bubble up.
func TestSummarize_LanguageModelError(t *testing.T) {
	t.Parallel()
	client, err := NewClient(stubProvider{name: "stub"}, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	if _, err := client.Summarize(context.Background(), core.SummaryRequest{Prompt: "hi"}); err == nil {
		t.Fatalf("expected language model error")
	}
}

// TestSummarize_WithSchema verifies structured output handling.
func TestSummarize_WithSchema(t *testing.T) {
	t.Parallel()
	object := map[string]any{"summary": "ok"}
	model := stubLanguageModel{provider: "stub", model: "model-2", objectResp: &fantasyai.ObjectResponse{Object: object}}
	client, err := NewClient(stubProvider{name: "stub", model: model}, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	schema := core.StructuredOutputSchema{
		Name:        "summary",
		Description: "summary schema",
		Required:    []string{"summary"},
		Properties: map[string]any{
			"summary": map[string]any{"type": "string"},
		},
	}
	result, err := client.Summarize(context.Background(), core.SummaryRequest{Prompt: "hi", Model: "model-2", Schema: &schema})
	if err != nil {
		t.Fatalf("summarize: %v", err)
	}
	var decoded map[string]any
	if err := json.Unmarshal([]byte(result.Text), &decoded); err != nil {
		t.Fatalf("unmarshal summary: %v", err)
	}
	if decoded["summary"] != "ok" {
		t.Fatalf("expected summary payload, got %v", decoded)
	}
}

// TestSummarize_WithSchema_RepairOnValidationError verifies repair prompt fallback on validation errors.
func TestSummarize_WithSchema_RepairOnValidationError(t *testing.T) {
	t.Parallel()
	response := &fantasyai.Response{Content: fantasyai.ResponseContent{fantasyai.TextContent{Text: `{"summary":"fixed","docstring_accuracy":"accurate","docstring_completeness":"complete","important_comments":[]}`}}}
	parseErr := &fantasyschema.ParseError{
		RawText:         `{"summary":"oops"}`,
		ValidationError: fmt.Errorf("validation failed: required field missing"),
	}
	model := stubLanguageModel{
		provider:     "stub",
		model:        "model-3",
		objectErr:    parseErr,
		generateResp: response,
	}
	client, err := NewClient(stubProvider{name: "stub", model: model}, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	schema := core.StructuredOutputSchema{
		Name:        "summary",
		Description: "summary schema",
		Required:    []string{"summary", "docstring_accuracy", "docstring_completeness", "important_comments"},
		Properties: map[string]any{
			"summary": map[string]any{"type": "string"},
			"docstring_accuracy": map[string]any{
				"type": "string",
				"enum": []string{"accurate", "partially_accurate", "inaccurate", "not_applicable"},
			},
			"docstring_completeness": map[string]any{
				"type": "string",
				"enum": []string{"complete", "partial", "missing", "not_applicable"},
			},
			"important_comments": map[string]any{
				"type": "array",
				"items": map[string]any{
					"type": "object",
					"properties": map[string]any{
						"type": map[string]any{"type": "string"},
						"text": map[string]any{"type": "string"},
					},
					"required":             []string{"type", "text"},
					"additionalProperties": false,
				},
			},
		},
		Strict: true,
	}
	result, err := client.Summarize(context.Background(), core.SummaryRequest{Prompt: "hi", Model: "model-3", Schema: &schema})
	if err != nil {
		t.Fatalf("summarize: %v", err)
	}
	if !strings.Contains(result.Text, "\"summary\":\"fixed\"") {
		t.Fatalf("expected repaired summary, got %q", result.Text)
	}
}

// TestSummarize_WithSchema_NoObjectGeneratedFallback verifies no-object failures fall back to JSON generation.
func TestSummarize_WithSchema_NoObjectGeneratedFallback(t *testing.T) {
	t.Parallel()
	response := &fantasyai.Response{
		Content: fantasyai.ResponseContent{
			fantasyai.TextContent{Text: `{"summary":"from-fallback"}`},
		},
	}
	noObject := &fantasyai.NoObjectGeneratedError{
		ParseError: fmt.Errorf("no tool call generated"),
	}
	model := stubLanguageModel{
		provider:     "stub",
		model:        "model-4",
		objectErr:    noObject,
		generateResp: response,
	}
	client, err := NewClient(stubProvider{name: "stub", model: model}, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	schema := core.StructuredOutputSchema{
		Name:     "summary",
		Required: []string{"summary"},
		Properties: map[string]any{
			"summary": map[string]any{"type": "string"},
		},
	}
	result, err := client.Summarize(context.Background(), core.SummaryRequest{Prompt: "hi", Model: "model-4", Schema: &schema})
	if err != nil {
		t.Fatalf("summarize: %v", err)
	}
	if !strings.Contains(result.Text, "\"summary\":\"from-fallback\"") {
		t.Fatalf("expected fallback summary, got %q", result.Text)
	}
}

// TestSummarize_WithSchema_InternalProviderErrorFallback verifies provider 5xx failures fall back to JSON generation.
func TestSummarize_WithSchema_InternalProviderErrorFallback(t *testing.T) {
	t.Parallel()
	response := &fantasyai.Response{
		Content: fantasyai.ResponseContent{
			fantasyai.TextContent{Text: `{"summary":"from-provider-fallback"}`},
		},
	}
	model := stubLanguageModel{
		provider: "stub",
		model:    "model-provider-fallback",
		objectErr: &fantasyai.ProviderError{
			StatusCode: http.StatusInternalServerError,
			Title:      "internal server error",
			Message:    "internal service error",
		},
		generateResp: response,
	}
	client, err := NewClient(stubProvider{name: "stub", model: model}, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	schema := core.StructuredOutputSchema{
		Name:     "summary",
		Required: []string{"summary"},
		Properties: map[string]any{
			"summary": map[string]any{"type": "string"},
		},
	}
	result, err := client.Summarize(context.Background(), core.SummaryRequest{Prompt: "hi", Model: "model-provider-fallback", Schema: &schema})
	if err != nil {
		t.Fatalf("summarize: %v", err)
	}
	if !strings.Contains(result.Text, "\"summary\":\"from-provider-fallback\"") {
		t.Fatalf("expected provider fallback summary, got %q", result.Text)
	}
}

// TestEmbed_NilClient verifies nil client handling.
func TestEmbed_NilClient(t *testing.T) {
	t.Parallel()
	var client *Client
	if _, err := client.Embed(context.Background(), core.EmbeddingRequest{}); err == nil {
		t.Fatalf("expected error for nil client")
	}
}

// TestEmbed_NoEmbedder verifies providers without embeddings are rejected.
func TestEmbed_NoEmbedder(t *testing.T) {
	t.Parallel()
	client, err := NewClient(stubProvider{name: "stub", model: stubLanguageModel{}}, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	if _, err := client.Embed(context.Background(), core.EmbeddingRequest{Inputs: []string{"a"}}); err == nil {
		t.Fatalf("expected embedder error")
	}
}

// TestEmbed_EmptyInputs verifies input validation.
func TestEmbed_EmptyInputs(t *testing.T) {
	t.Parallel()
	provider := stubEmbeddingProvider{stubProvider: stubProvider{name: "stub", model: stubLanguageModel{}}, embedModel: stubEmbeddingModel{}}
	client, err := NewClient(provider, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	if _, err := client.Embed(context.Background(), core.EmbeddingRequest{}); err == nil {
		t.Fatalf("expected empty input error")
	}
}

// TestEmbed_ResponseNil verifies nil embedding responses error.
func TestEmbed_ResponseNil(t *testing.T) {
	t.Parallel()
	provider := stubEmbeddingProvider{
		stubProvider: stubProvider{name: "stub", model: stubLanguageModel{}},
		embedModel:   stubEmbeddingModel{response: nil},
	}
	client, err := NewClient(provider, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	if _, err := client.Embed(context.Background(), core.EmbeddingRequest{Inputs: []string{"a"}}); err == nil {
		t.Fatalf("expected nil response error")
	}
}

// TestEmbed_SingleInput verifies embedding conversion for a single input.
func TestEmbed_SingleInput(t *testing.T) {
	t.Parallel()
	response := &fantasyai.EmbeddingResponse{
		Model: "embed-1",
		Embeddings: []fantasyai.Embedding{{
			Index:  0,
			Vector: []float32{0.1, 0.2},
		}},
	}
	provider := stubEmbeddingProvider{
		stubProvider: stubProvider{name: "stub", model: stubLanguageModel{}},
		embedModel:   stubEmbeddingModel{provider: "stub", model: "embed-1", response: response},
	}
	client, err := NewClient(provider, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	result, err := client.Embed(context.Background(), core.EmbeddingRequest{Inputs: []string{"a"}, Model: "embed-1"})
	if err != nil {
		t.Fatalf("embed: %v", err)
	}
	if len(result.Vectors) != 1 || len(result.Vectors[0]) != 2 {
		t.Fatalf("unexpected vectors: %v", result.Vectors)
	}
	if result.Model != "embed-1" {
		t.Fatalf("expected embed model, got %q", result.Model)
	}
}

// TestObjectPayload_RawText verifies raw text payloads are returned as-is.
func TestObjectPayload_RawText(t *testing.T) {
	t.Parallel()
	payload, err := objectPayload(&fantasyai.ObjectResponse{RawText: "{\"ok\":true}"})
	if err != nil {
		t.Fatalf("object payload: %v", err)
	}
	if payload != "{\"ok\":true}" {
		t.Fatalf("expected raw payload, got %q", payload)
	}
}

// TestObjectPayload_Object verifies object payloads are marshaled to JSON.
func TestObjectPayload_Object(t *testing.T) {
	t.Parallel()
	payload, err := objectPayload(&fantasyai.ObjectResponse{Object: map[string]any{"ok": true}})
	if err != nil {
		t.Fatalf("object payload: %v", err)
	}
	var decoded map[string]any
	if err := json.Unmarshal([]byte(payload), &decoded); err != nil {
		t.Fatalf("unmarshal payload: %v", err)
	}
	if decoded["ok"] != true {
		t.Fatalf("expected ok payload, got %v", decoded)
	}
}

// TestObjectPayload_Nil verifies nil responses return errors.
func TestObjectPayload_Nil(t *testing.T) {
	t.Parallel()
	if _, err := objectPayload(nil); err == nil {
		t.Fatalf("expected error for nil response")
	}
}

// TestSchemaFromStructuredOutput verifies schema conversion covers properties and requirements.
func TestSchemaFromStructuredOutput(t *testing.T) {
	t.Parallel()
	input := core.StructuredOutputSchema{
		Description: "schema",
		Required:    []string{"title"},
		Properties: map[string]any{
			"title": map[string]any{
				"type":        "string",
				"description": "title",
				"minLength":   1,
			},
			"count": map[string]any{
				"type":    "integer",
				"minimum": 1,
				"maximum": 10,
			},
		},
	}
	converted := schemaFromStructuredOutput(input)
	if converted.Type != "object" {
		t.Fatalf("expected object schema, got %q", converted.Type)
	}
	if len(converted.Properties) != 2 {
		t.Fatalf("expected properties, got %v", converted.Properties)
	}
	if converted.Properties["title"].MinLength == nil || *converted.Properties["title"].MinLength != 1 {
		t.Fatalf("expected title minLength")
	}
	if converted.Properties["count"].Minimum == nil || *converted.Properties["count"].Minimum != 1 {
		t.Fatalf("expected count minimum")
	}
}

// TestNormalizeJSONPayload_MissingRequired verifies required field validation.
func TestNormalizeJSONPayload_MissingRequired(t *testing.T) {
	t.Parallel()
	schema := &core.StructuredOutputSchema{
		Required: []string{"summary"},
	}
	if _, err := normalizeJSONPayload(`{"docstring_accuracy":"accurate"}`, schema); err == nil {
		t.Fatalf("expected missing required field error")
	}
}

// TestNormalizeJSONPayload_InvalidJSON verifies invalid JSON is rejected.
func TestNormalizeJSONPayload_InvalidJSON(t *testing.T) {
	t.Parallel()
	if _, err := normalizeJSONPayload("not-json", nil); err == nil {
		t.Fatalf("expected invalid JSON error")
	}
}

// TestNormalizeJSONPayload_ExtractsJSONObject verifies JSON extraction from mixed text.
func TestNormalizeJSONPayload_ExtractsJSONObject(t *testing.T) {
	t.Parallel()
	text := "prefix {\"summary\":\"ok\"} suffix"
	out, err := normalizeJSONPayload(text, nil)
	if err != nil {
		t.Fatalf("normalize JSON payload: %v", err)
	}
	if !strings.Contains(out, "\"summary\":\"ok\"") {
		t.Fatalf("expected normalized JSON, got %q", out)
	}
}

// TestExtractRepairText_ParseError verifies raw text extraction from schema parse errors.
func TestExtractRepairText_ParseError(t *testing.T) {
	t.Parallel()
	parseErr := &fantasyschema.ParseError{
		RawText:         `{"summary":"oops"}`,
		ValidationError: fmt.Errorf("validation failed"),
	}
	raw, detail, ok := extractRepairText(parseErr)
	if !ok {
		t.Fatalf("expected repair extraction to succeed")
	}
	if raw == "" {
		t.Fatalf("expected raw text")
	}
	if detail == nil {
		t.Fatalf("expected detail error")
	}
}

// TestRepairStructuredSummary_Succeeds verifies repair fallback returns corrected JSON.
func TestRepairStructuredSummary_Succeeds(t *testing.T) {
	t.Parallel()
	response := &fantasyai.Response{Content: fantasyai.ResponseContent{fantasyai.TextContent{Text: `{"summary":"fixed","docstring_accuracy":"accurate","docstring_completeness":"complete","important_comments":[]}`}}}
	parseErr := &fantasyschema.ParseError{
		RawText:         `{"summary":"oops"}`,
		ValidationError: fmt.Errorf("validation failed: required field missing"),
	}
	model := stubLanguageModel{
		provider:     "stub",
		model:        "model-4",
		objectErr:    parseErr,
		generateResp: response,
	}
	client, err := NewClient(stubProvider{name: "stub", model: model}, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	schema := core.StructuredOutputSchema{
		Name:        "summary",
		Description: "summary schema",
		Required:    []string{"summary", "docstring_accuracy", "docstring_completeness", "important_comments"},
		Properties: map[string]any{
			"summary": map[string]any{"type": "string"},
			"docstring_accuracy": map[string]any{
				"type": "string",
				"enum": []string{"accurate", "partially_accurate", "inaccurate", "not_applicable"},
			},
			"docstring_completeness": map[string]any{
				"type": "string",
				"enum": []string{"complete", "partial", "missing", "not_applicable"},
			},
			"important_comments": map[string]any{
				"type": "array",
				"items": map[string]any{
					"type": "object",
					"properties": map[string]any{
						"type": map[string]any{"type": "string"},
						"text": map[string]any{"type": "string"},
					},
					"required":             []string{"type", "text"},
					"additionalProperties": false,
				},
			},
		},
		Strict: true,
	}
	result, ok := client.repairStructuredSummary(context.Background(), model, fantasyai.Prompt{fantasyai.NewUserMessage("repair")}, core.SummaryRequest{Schema: &schema}, parseErr)
	if !ok {
		t.Fatalf("expected repair to succeed")
	}
	if !strings.Contains(result.Text, "\"summary\":\"fixed\"") {
		t.Fatalf("expected repaired summary, got %q", result.Text)
	}
}

// TestRepairStructuredSummary_FallsBackToOriginalPrompt verifies original prompt fallback when repair generation fails.
func TestRepairStructuredSummary_FallsBackToOriginalPrompt(t *testing.T) {
	t.Parallel()
	response := &fantasyai.Response{Content: fantasyai.ResponseContent{fantasyai.TextContent{Text: `{"summary":"fixed","docstring_accuracy":"accurate","docstring_completeness":"complete","important_comments":[]}`}}}
	parseErr := &fantasyschema.ParseError{
		RawText:         `{"summary":"oops"}`,
		ValidationError: fmt.Errorf("validation failed: required field missing"),
	}
	var sawRepair bool
	model := stubLanguageModel{
		provider:  "stub",
		model:     "model-5",
		objectErr: parseErr,
		generateFn: func(call fantasyai.Call) (*fantasyai.Response, error) {
			if strings.Contains(promptText(call.Prompt), "Repair requirements:") {
				sawRepair = true
				return nil, fmt.Errorf("repair failed")
			}
			return response, nil
		},
	}
	client, err := NewClient(stubProvider{name: "stub", model: model}, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	schema := core.StructuredOutputSchema{
		Name:        "summary",
		Description: "summary schema",
		Required:    []string{"summary", "docstring_accuracy", "docstring_completeness", "important_comments"},
		Properties: map[string]any{
			"summary": map[string]any{"type": "string"},
			"docstring_accuracy": map[string]any{
				"type": "string",
				"enum": []string{"accurate", "partially_accurate", "inaccurate", "not_applicable"},
			},
			"docstring_completeness": map[string]any{
				"type": "string",
				"enum": []string{"complete", "partial", "missing", "not_applicable"},
			},
			"important_comments": map[string]any{
				"type": "array",
				"items": map[string]any{
					"type": "object",
					"properties": map[string]any{
						"type": map[string]any{"type": "string"},
						"text": map[string]any{"type": "string"},
					},
					"required":             []string{"type", "text"},
					"additionalProperties": false,
				},
			},
		},
		Strict: true,
	}
	result, ok := client.repairStructuredSummary(context.Background(), model, fantasyai.Prompt{fantasyai.NewUserMessage("original prompt")}, core.SummaryRequest{Schema: &schema}, parseErr)
	if !ok {
		t.Fatalf("expected repair fallback to succeed")
	}
	if !sawRepair {
		t.Fatalf("expected repair attempt before fallback")
	}
	if !strings.Contains(result.Text, "\"summary\":\"fixed\"") {
		t.Fatalf("expected repaired summary, got %q", result.Text)
	}
}

// TestGenerateJSONFallback_NilResponse verifies nil responses error.
func TestGenerateJSONFallback_NilResponse(t *testing.T) {
	t.Parallel()
	model := stubLanguageModel{provider: "stub", model: "model-6", generateResp: nil}
	client, err := NewClient(stubProvider{name: "stub", model: model}, nil, "stub")
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	if _, err := client.generateJSONFallback(context.Background(), model, fantasyai.Prompt{fantasyai.NewUserMessage("hi")}, core.SummaryRequest{}); err == nil {
		t.Fatalf("expected nil response error")
	}
}

// TestSummarySchemaText_NilSchema verifies nil schema errors.
func TestSummarySchemaText_NilSchema(t *testing.T) {
	t.Parallel()
	if _, err := summarySchemaText(nil); err == nil {
		t.Fatalf("expected nil schema error")
	}
}

// TestExtractRepairText_NoObject verifies extraction from no-object errors.
func TestExtractRepairText_NoObject(t *testing.T) {
	t.Parallel()
	noObject := &fantasyai.NoObjectGeneratedError{
		RawText:         `{"summary":"oops"}`,
		ValidationError: fmt.Errorf("validation failed"),
	}
	raw, detail, ok := extractRepairText(noObject)
	if !ok {
		t.Fatalf("expected repair extraction to succeed")
	}
	if raw == "" {
		t.Fatalf("expected raw text")
	}
	if detail == nil {
		t.Fatalf("expected detail error")
	}
}

// TestShouldFallbackStructuredProviderError verifies fallback status-code handling.
func TestShouldFallbackStructuredProviderError(t *testing.T) {
	t.Parallel()
	if !shouldFallbackStructuredProviderError(&fantasyai.ProviderError{StatusCode: http.StatusBadRequest}) {
		t.Fatalf("expected 400 provider error to fall back")
	}
	if !shouldFallbackStructuredProviderError(&fantasyai.ProviderError{StatusCode: http.StatusInternalServerError}) {
		t.Fatalf("expected 500 provider error to fall back")
	}
	if shouldFallbackStructuredProviderError(&fantasyai.ProviderError{StatusCode: http.StatusUnauthorized}) {
		t.Fatalf("did not expect 401 provider error to fall back")
	}
}

// promptText returns the concatenated text parts of a prompt.
func promptText(prompt fantasyai.Prompt) string {
	var builder strings.Builder
	for _, message := range prompt {
		for _, part := range message.Content {
			textPart, ok := fantasyai.AsMessagePart[fantasyai.TextPart](part)
			if !ok {
				continue
			}
			builder.WriteString(textPart.Text)
		}
	}
	return builder.String()
}

// TestSchemaFromAny_Unsupported verifies unsupported schema fragments are dropped.
func TestSchemaFromAny_Unsupported(t *testing.T) {
	t.Parallel()
	if _, ok := schemaFromAny("nope"); ok {
		t.Fatalf("expected unsupported schema fragment")
	}
}

// TestStringSlice verifies mixed slice conversions.
func TestStringSlice(t *testing.T) {
	t.Parallel()
	stringsOut := stringSlice([]string{"a"})
	if len(stringsOut) != 1 || stringsOut[0] != "a" {
		t.Fatalf("expected string slice, got %v", stringsOut)
	}
	anyOut := stringSlice([]any{"b", 1})
	if len(anyOut) != 1 || anyOut[0] != "b" {
		t.Fatalf("expected any slice conversion, got %v", anyOut)
	}
	if stringSlice(123) != nil {
		t.Fatalf("expected nil for unsupported slice")
	}
}

// TestPointerHelpers verifies numeric pointer helpers.
func TestPointerHelpers(t *testing.T) {
	t.Parallel()
	if int64Ptr(0) != nil {
		t.Fatalf("expected nil int64 ptr for zero")
	}
	if float64Ptr(-1) != nil {
		t.Fatalf("expected nil float64 ptr for negative")
	}
	if intPtrFromAny(0) != nil {
		t.Fatalf("expected nil int ptr for zero")
	}
	if float64PtrFromAny(0) != nil {
		t.Fatalf("expected nil float64 ptr for zero")
	}
	if intPtrFromAny(2) == nil {
		t.Fatalf("expected int ptr for positive int")
	}
	if float64PtrFromAny(2.5) == nil {
		t.Fatalf("expected float64 ptr for float")
	}
}

// TestWithTimeout verifies timeout behavior.
func TestWithTimeout(t *testing.T) {
	t.Parallel()
	ctx := context.Background()
	newCtx, cancel := withTimeout(ctx, 50*time.Millisecond)
	defer cancel()
	if deadline, ok := newCtx.Deadline(); !ok || deadline.IsZero() {
		t.Fatalf("expected deadline for timeout context")
	}
	if sameCtx, _ := withTimeout(ctx, 0); sameCtx != ctx {
		t.Fatalf("expected original context when timeout is zero")
	}
}
