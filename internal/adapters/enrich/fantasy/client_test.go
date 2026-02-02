// Package fantasy provides tests for the Fantasy enrichment adapter.
package fantasy

import (
	"context"
	"encoding/json"
	"errors"
	"testing"
	"time"

	fantasyai "charm.land/fantasy"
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
	objectResp   *fantasyai.ObjectResponse
	objectErr    error
}

// Generate returns a canned response or error.
func (m stubLanguageModel) Generate(_ context.Context, _ fantasyai.Call) (*fantasyai.Response, error) {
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
	if _, err := NewClient(nil, nil); err == nil {
		t.Fatalf("expected error for nil provider")
	}
}

// TestSummarize_NilClient verifies nil client handling.
func TestSummarize_NilClient(t *testing.T) {
	var client *Client
	if _, err := client.Summarize(context.Background(), core.SummaryRequest{}); err == nil {
		t.Fatalf("expected error for nil client")
	}
}

// TestSummarize_NilProvider verifies nil provider handling.
func TestSummarize_NilProvider(t *testing.T) {
	client := &Client{}
	if _, err := client.Summarize(context.Background(), core.SummaryRequest{}); err == nil {
		t.Fatalf("expected error for nil provider")
	}
}

// TestSummarize_NoSchema verifies text responses without schema.
func TestSummarize_NoSchema(t *testing.T) {
	response := &fantasyai.Response{Content: fantasyai.ResponseContent{fantasyai.TextContent{Text: "hello"}}}
	model := stubLanguageModel{provider: "stub", model: "model-1", generateResp: response}
	client, err := NewClient(stubProvider{name: "stub", model: model}, nil)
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

// TestSummarize_LanguageModelError verifies language model errors bubble up.
func TestSummarize_LanguageModelError(t *testing.T) {
	client, err := NewClient(stubProvider{name: "stub"}, nil)
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	if _, err := client.Summarize(context.Background(), core.SummaryRequest{Prompt: "hi"}); err == nil {
		t.Fatalf("expected language model error")
	}
}

// TestSummarize_WithSchema verifies structured output handling.
func TestSummarize_WithSchema(t *testing.T) {
	object := map[string]any{"summary": "ok"}
	model := stubLanguageModel{provider: "stub", model: "model-2", objectResp: &fantasyai.ObjectResponse{Object: object}}
	client, err := NewClient(stubProvider{name: "stub", model: model}, nil)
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

// TestEmbed_NilClient verifies nil client handling.
func TestEmbed_NilClient(t *testing.T) {
	var client *Client
	if _, err := client.Embed(context.Background(), core.EmbeddingRequest{}); err == nil {
		t.Fatalf("expected error for nil client")
	}
}

// TestEmbed_NoEmbedder verifies providers without embeddings are rejected.
func TestEmbed_NoEmbedder(t *testing.T) {
	client, err := NewClient(stubProvider{name: "stub", model: stubLanguageModel{}}, nil)
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	if _, err := client.Embed(context.Background(), core.EmbeddingRequest{Inputs: []string{"a"}}); err == nil {
		t.Fatalf("expected embedder error")
	}
}

// TestEmbed_EmptyInputs verifies input validation.
func TestEmbed_EmptyInputs(t *testing.T) {
	provider := stubEmbeddingProvider{stubProvider: stubProvider{name: "stub", model: stubLanguageModel{}}, embedModel: stubEmbeddingModel{}}
	client, err := NewClient(provider, nil)
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	if _, err := client.Embed(context.Background(), core.EmbeddingRequest{}); err == nil {
		t.Fatalf("expected empty input error")
	}
}

// TestEmbed_ResponseNil verifies nil embedding responses error.
func TestEmbed_ResponseNil(t *testing.T) {
	provider := stubEmbeddingProvider{
		stubProvider: stubProvider{name: "stub", model: stubLanguageModel{}},
		embedModel:   stubEmbeddingModel{response: nil},
	}
	client, err := NewClient(provider, nil)
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	if _, err := client.Embed(context.Background(), core.EmbeddingRequest{Inputs: []string{"a"}}); err == nil {
		t.Fatalf("expected nil response error")
	}
}

// TestEmbed_SingleInput verifies embedding conversion for a single input.
func TestEmbed_SingleInput(t *testing.T) {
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
	client, err := NewClient(provider, nil)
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
	if _, err := objectPayload(nil); err == nil {
		t.Fatalf("expected error for nil response")
	}
}

// TestSchemaFromStructuredOutput verifies schema conversion covers properties and requirements.
func TestSchemaFromStructuredOutput(t *testing.T) {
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

// TestSchemaFromAny_Unsupported verifies unsupported schema fragments are dropped.
func TestSchemaFromAny_Unsupported(t *testing.T) {
	if _, ok := schemaFromAny("nope"); ok {
		t.Fatalf("expected unsupported schema fragment")
	}
}

// TestStringSlice verifies mixed slice conversions.
func TestStringSlice(t *testing.T) {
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
