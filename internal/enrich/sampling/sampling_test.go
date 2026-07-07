// Package sampling tests verify the MCP-sampling ChatModel maps a text prompt
// to a CreateMessageParams, extracts the result text, and fails loud on a
// missing session / empty prompt / empty or nil result.
package sampling

import (
	"context"
	"errors"
	"testing"

	"github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/evanmschultz/hylla/internal/ports"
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

// staticAssertChatModel confirms *Provider satisfies ports.ChatModel at compile
// time.
var _ ports.ChatModel = (*Provider)(nil)

// TestGenerate_MapsPromptToParamsAndText verifies the round-trip mapping:
// prompt -> CreateMessageParams.Messages/MaxTokens and CreateMessageResult.Content
// -> returned text.
func TestGenerate_MapsPromptToParamsAndText(t *testing.T) {
	t.Parallel()
	fake := &fakeSampler{
		result: &mcp.CreateMessageResult{
			Content:    &mcp.TextContent{Text: "the summary"},
			Model:      "client-model",
			StopReason: "endTurn",
		},
	}
	provider := newProviderWithSampler(fake, "sampling", "hint-model")

	got, err := provider.Generate(context.Background(), "summarize this node")
	if err != nil {
		t.Fatalf("generate: %v", err)
	}
	if got != "the summary" {
		t.Fatalf("expected summary text, got %q", got)
	}

	if fake.gotParams == nil {
		t.Fatalf("expected CreateMessage to be called")
	}
	if fake.gotParams.MaxTokens != defaultMaxTokens {
		t.Fatalf("expected default max tokens %d, got %d", defaultMaxTokens, fake.gotParams.MaxTokens)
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

// TestGenerate_EmptyContentFailsLoud verifies the provider never returns an
// empty summary silently when the client returns blank/whitespace content.
func TestGenerate_EmptyContentFailsLoud(t *testing.T) {
	t.Parallel()
	fake := &fakeSampler{result: &mcp.CreateMessageResult{Content: &mcp.TextContent{Text: "   "}}}
	provider := newProviderWithSampler(fake, "sampling", "hint")
	if _, err := provider.Generate(context.Background(), "hi"); err == nil {
		t.Fatalf("expected fail-loud error on empty content")
	}
}

// TestGenerate_NilResultFailsLoud verifies a nil result from the client errors.
func TestGenerate_NilResultFailsLoud(t *testing.T) {
	t.Parallel()
	fake := &fakeSampler{result: nil}
	provider := newProviderWithSampler(fake, "sampling", "hint")
	if _, err := provider.Generate(context.Background(), "hi"); err == nil {
		t.Fatalf("expected error on nil result")
	}
}

// TestGenerate_CreateMessageErrorWraps verifies session errors bubble up wrapped.
func TestGenerate_CreateMessageErrorWraps(t *testing.T) {
	t.Parallel()
	sentinel := errors.New("client refused")
	fake := &fakeSampler{err: sentinel}
	provider := newProviderWithSampler(fake, "sampling", "hint")
	if _, err := provider.Generate(context.Background(), "hi"); !errors.Is(err, sentinel) {
		t.Fatalf("expected wrapped sentinel, got %v", err)
	}
}

// TestGenerate_EmptyPromptFailsLoud verifies a blank prompt errors before any
// session call.
func TestGenerate_EmptyPromptFailsLoud(t *testing.T) {
	t.Parallel()
	fake := &fakeSampler{result: &mcp.CreateMessageResult{Content: &mcp.TextContent{Text: "x"}}}
	provider := newProviderWithSampler(fake, "sampling", "hint")
	if _, err := provider.Generate(context.Background(), "   "); err == nil {
		t.Fatalf("expected error on empty prompt")
	}
	if fake.gotParams != nil {
		t.Fatalf("expected no CreateMessage call on empty prompt")
	}
}

// TestNewProvider_NilSessionInert verifies a nil *mcp.ServerSession yields a
// provider whose Generate fails loud with ErrNoSession rather than producing
// empty summaries.
func TestNewProvider_NilSessionInert(t *testing.T) {
	t.Parallel()
	provider := NewProvider(nil, "sampling", "hint")
	if _, err := provider.Generate(context.Background(), "hi"); !errors.Is(err, ErrNoSession) {
		t.Fatalf("expected ErrNoSession, got %v", err)
	}
}

// TestProviderMetadata verifies the Name/ModelHint provenance accessors.
func TestProviderMetadata(t *testing.T) {
	t.Parallel()
	fake := &fakeSampler{result: &mcp.CreateMessageResult{Content: &mcp.TextContent{Text: "x"}}}
	provider := newProviderWithSampler(fake, "my-sampling", "my-model")
	if provider.Name() != "my-sampling" {
		t.Fatalf("expected provider name, got %q", provider.Name())
	}
	if provider.ModelHint() != "my-model" {
		t.Fatalf("expected model hint, got %q", provider.ModelHint())
	}
}
