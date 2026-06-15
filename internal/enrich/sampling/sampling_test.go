// Package sampling tests verify the MCP-sampling Fantasy provider maps
// Call->CreateMessageParams->Response and fails loud on unsupported modes.
package sampling

import (
	"context"
	"errors"
	"testing"

	fantasyai "charm.land/fantasy"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

// fakeSampler is an in-memory sampler seam: it records the params it received
// and returns a canned result/error, so Generate can be exercised without a
// live MCP client or *mcp.ServerSession.
type fakeSampler struct {
	gotParams *mcp.CreateMessageParams
	result    *mcp.CreateMessageResult
	err       error
}

func (f *fakeSampler) CreateMessage(_ context.Context, params *mcp.CreateMessageParams) (*mcp.CreateMessageResult, error) {
	f.gotParams = params
	return f.result, f.err
}

// TestGenerate_MapsCallToParamsAndResponse verifies the full round-trip mapping:
// prompt -> CreateMessageParams.Messages/SystemPrompt/MaxTokens and
// CreateMessageResult -> *fantasy.Response content + finish reason.
func TestGenerate_MapsCallToParamsAndResponse(t *testing.T) {
	t.Parallel()
	fake := &fakeSampler{
		result: &mcp.CreateMessageResult{
			Content:    &mcp.TextContent{Text: "the summary"},
			Model:      "client-model",
			StopReason: "endTurn",
		},
	}
	provider := newProviderWithSampler(fake, "sampling", "hint-model")
	model, err := provider.LanguageModel(context.Background(), "ignored")
	if err != nil {
		t.Fatalf("language model: %v", err)
	}

	maxTok := int64(512)
	temp := 0.3
	call := fantasyai.Call{
		Prompt: fantasyai.Prompt{
			fantasyai.NewSystemMessage("you are a summarizer"),
			fantasyai.NewUserMessage("summarize this node"),
		},
		MaxOutputTokens: &maxTok,
		Temperature:     &temp,
	}
	resp, err := model.Generate(context.Background(), call)
	if err != nil {
		t.Fatalf("generate: %v", err)
	}

	// Response mapping.
	if got := resp.Content.Text(); got != "the summary" {
		t.Fatalf("expected summary text, got %q", got)
	}
	if resp.FinishReason != fantasyai.FinishReasonStop {
		t.Fatalf("expected stop finish reason, got %q", resp.FinishReason)
	}

	// Params mapping.
	if fake.gotParams == nil {
		t.Fatalf("expected CreateMessage to be called")
	}
	if fake.gotParams.MaxTokens != 512 {
		t.Fatalf("expected max tokens 512, got %d", fake.gotParams.MaxTokens)
	}
	if fake.gotParams.Temperature != 0.3 {
		t.Fatalf("expected temperature 0.3, got %v", fake.gotParams.Temperature)
	}
	if fake.gotParams.SystemPrompt != "you are a summarizer" {
		t.Fatalf("expected system prompt, got %q", fake.gotParams.SystemPrompt)
	}
	if len(fake.gotParams.Messages) != 1 {
		t.Fatalf("expected 1 user message, got %d", len(fake.gotParams.Messages))
	}
	if fake.gotParams.Messages[0].Role != mcp.Role("user") {
		t.Fatalf("expected user role, got %q", fake.gotParams.Messages[0].Role)
	}
	tc, ok := fake.gotParams.Messages[0].Content.(*mcp.TextContent)
	if !ok || tc.Text != "summarize this node" {
		t.Fatalf("expected user text content, got %#v", fake.gotParams.Messages[0].Content)
	}
}

// TestGenerate_DefaultMaxTokens verifies the package default is used when the
// Call omits MaxOutputTokens.
func TestGenerate_DefaultMaxTokens(t *testing.T) {
	t.Parallel()
	fake := &fakeSampler{result: &mcp.CreateMessageResult{Content: &mcp.TextContent{Text: "x"}}}
	provider := newProviderWithSampler(fake, "sampling", "hint")
	model, _ := provider.LanguageModel(context.Background(), "")
	if _, err := model.Generate(context.Background(), fantasyai.Call{
		Prompt: fantasyai.Prompt{fantasyai.NewUserMessage("hi")},
	}); err != nil {
		t.Fatalf("generate: %v", err)
	}
	if fake.gotParams.MaxTokens != defaultMaxTokens {
		t.Fatalf("expected default max tokens %d, got %d", defaultMaxTokens, fake.gotParams.MaxTokens)
	}
}

// TestGenerate_StopReasonMapping verifies MCP stop reasons map to Fantasy
// finish reasons.
func TestGenerate_StopReasonMapping(t *testing.T) {
	t.Parallel()
	cases := []struct {
		reason string
		want   fantasyai.FinishReason
	}{
		{"maxTokens", fantasyai.FinishReasonLength},
		{"toolUse", fantasyai.FinishReasonToolCalls},
		{"stopSequence", fantasyai.FinishReasonStop},
		{"", fantasyai.FinishReasonStop},
		{"weird", fantasyai.FinishReasonStop},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.reason, func(t *testing.T) {
			t.Parallel()
			fake := &fakeSampler{result: &mcp.CreateMessageResult{
				Content:    &mcp.TextContent{Text: "x"},
				StopReason: tc.reason,
			}}
			provider := newProviderWithSampler(fake, "sampling", "hint")
			model, _ := provider.LanguageModel(context.Background(), "")
			resp, err := model.Generate(context.Background(), fantasyai.Call{
				Prompt: fantasyai.Prompt{fantasyai.NewUserMessage("hi")},
			})
			if err != nil {
				t.Fatalf("generate: %v", err)
			}
			if resp.FinishReason != tc.want {
				t.Fatalf("stop %q: expected %q, got %q", tc.reason, tc.want, resp.FinishReason)
			}
		})
	}
}

// TestGenerate_EmptyContentFailsLoud verifies the provider never returns an
// empty summary silently when the client returns blank/whitespace content.
func TestGenerate_EmptyContentFailsLoud(t *testing.T) {
	t.Parallel()
	fake := &fakeSampler{result: &mcp.CreateMessageResult{Content: &mcp.TextContent{Text: "   "}}}
	provider := newProviderWithSampler(fake, "sampling", "hint")
	model, _ := provider.LanguageModel(context.Background(), "")
	if _, err := model.Generate(context.Background(), fantasyai.Call{
		Prompt: fantasyai.Prompt{fantasyai.NewUserMessage("hi")},
	}); err == nil {
		t.Fatalf("expected fail-loud error on empty content")
	}
}

// TestGenerate_NilResultFailsLoud verifies a nil result from the client errors.
func TestGenerate_NilResultFailsLoud(t *testing.T) {
	t.Parallel()
	fake := &fakeSampler{result: nil}
	provider := newProviderWithSampler(fake, "sampling", "hint")
	model, _ := provider.LanguageModel(context.Background(), "")
	if _, err := model.Generate(context.Background(), fantasyai.Call{
		Prompt: fantasyai.Prompt{fantasyai.NewUserMessage("hi")},
	}); err == nil {
		t.Fatalf("expected error on nil result")
	}
}

// TestGenerate_CreateMessageErrorWraps verifies session errors bubble up wrapped.
func TestGenerate_CreateMessageErrorWraps(t *testing.T) {
	t.Parallel()
	sentinel := errors.New("client refused")
	fake := &fakeSampler{err: sentinel}
	provider := newProviderWithSampler(fake, "sampling", "hint")
	model, _ := provider.LanguageModel(context.Background(), "")
	_, err := model.Generate(context.Background(), fantasyai.Call{
		Prompt: fantasyai.Prompt{fantasyai.NewUserMessage("hi")},
	})
	if !errors.Is(err, sentinel) {
		t.Fatalf("expected wrapped sentinel, got %v", err)
	}
}

// TestGenerate_EmptyPromptFailsLoud verifies a prompt with no text content errors.
func TestGenerate_EmptyPromptFailsLoud(t *testing.T) {
	t.Parallel()
	fake := &fakeSampler{result: &mcp.CreateMessageResult{Content: &mcp.TextContent{Text: "x"}}}
	provider := newProviderWithSampler(fake, "sampling", "hint")
	model, _ := provider.LanguageModel(context.Background(), "")
	if _, err := model.Generate(context.Background(), fantasyai.Call{Prompt: fantasyai.Prompt{}}); err == nil {
		t.Fatalf("expected error on empty prompt")
	}
}

// TestNewProvider_NilSessionInert verifies a nil *mcp.ServerSession yields a
// provider whose LanguageModel/Generate fail loud with ErrNoSession rather than
// producing empty summaries.
func TestNewProvider_NilSessionInert(t *testing.T) {
	t.Parallel()
	provider := NewProvider(nil, "sampling", "hint")
	if _, err := provider.LanguageModel(context.Background(), ""); !errors.Is(err, ErrNoSession) {
		t.Fatalf("expected ErrNoSession, got %v", err)
	}
}

// TestUnsupportedModes verifies streaming and structured-object methods return
// the typed ErrSamplingUnsupported sentinel.
func TestUnsupportedModes(t *testing.T) {
	t.Parallel()
	fake := &fakeSampler{result: &mcp.CreateMessageResult{Content: &mcp.TextContent{Text: "x"}}}
	provider := newProviderWithSampler(fake, "sampling", "hint")
	model, _ := provider.LanguageModel(context.Background(), "")

	if _, err := model.Stream(context.Background(), fantasyai.Call{}); !errors.Is(err, ErrSamplingUnsupported) {
		t.Fatalf("Stream: expected ErrSamplingUnsupported, got %v", err)
	}
	if _, err := model.GenerateObject(context.Background(), fantasyai.ObjectCall{}); !errors.Is(err, ErrSamplingUnsupported) {
		t.Fatalf("GenerateObject: expected ErrSamplingUnsupported, got %v", err)
	}
	if _, err := model.StreamObject(context.Background(), fantasyai.ObjectCall{}); !errors.Is(err, ErrSamplingUnsupported) {
		t.Fatalf("StreamObject: expected ErrSamplingUnsupported, got %v", err)
	}
}

// TestProviderAndModelMetadata verifies the Name/Provider/Model accessors.
func TestProviderAndModelMetadata(t *testing.T) {
	t.Parallel()
	fake := &fakeSampler{result: &mcp.CreateMessageResult{Content: &mcp.TextContent{Text: "x"}}}
	provider := newProviderWithSampler(fake, "my-sampling", "my-model")
	if provider.Name() != "my-sampling" {
		t.Fatalf("expected provider name, got %q", provider.Name())
	}
	model, _ := provider.LanguageModel(context.Background(), "")
	if model.Provider() != "my-sampling" {
		t.Fatalf("expected model provider, got %q", model.Provider())
	}
	if model.Model() != "my-model" {
		t.Fatalf("expected model hint, got %q", model.Model())
	}
}
