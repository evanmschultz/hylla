// Package sampling provides a token-free MCP-sampling enrichment provider per
// SPEC §7.7. Its Provider implements ports.ChatModel by delegating Generate to
// an MCP client's sampling capability (sampling/createMessage), so Hylla can
// enrich graph nodes without ever holding an LLM API key — the MCP client (the
// user's host) supplies the model.
//
// This is the WHY: the §7.7 "token-free" mode routes every LLM call back
// through the connected MCP client via (*mcp.ServerSession).CreateMessage. The
// fantasy-direct adapter (internal/enrich/fantasy) is the API-key fallback; a
// composite selector (internal/enrich/composite) picks between them. Only
// single-shot Generate is needed — MCP sampling is a one-shot request/response
// with no streaming or schema-enforcement surface, so the ChatModel seam (text
// in, text out) is the exact shape this path supports.
package sampling

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/evanmschultz/hylla/internal/ports"
)

// ErrNoSession is the typed sentinel returned when the provider was constructed
// without a sampling session (a nil sampler). Per SPEC §7.7 enrichment with no
// backend is a fail-loud condition — we never return an empty summary silently.
var ErrNoSession = errors.New("sampling: no MCP sampling session is wired")

// sampler is the narrow seam this package depends on, satisfied by
// *mcp.ServerSession at runtime and by a fake in tests. CreateMessage is a
// concrete method on the SDK's *ServerSession, so depending on this one-method
// interface (rather than the concrete type) keeps the provider unit-testable
// without a live MCP client while still accepting the real session unchanged.
type sampler interface {
	CreateMessage(ctx context.Context, params *mcp.CreateMessageParams) (*mcp.CreateMessageResult, error)
}

// defaultMaxTokens bounds the sampling request. CreateMessageParams.MaxTokens is
// required by the MCP schema, so a positive default avoids requesting zero
// tokens (which a client would reject or treat as "no output").
const defaultMaxTokens int64 = 2048

// Provider is the MCP-sampling-backed ports.ChatModel. Its Generate routes a
// single-shot text prompt through the injected sampling session and returns the
// client's reply text.
//
// Compile-time assertion that *Provider satisfies ports.ChatModel — a breakage
// is caught at build time, not at the call site.
var _ ports.ChatModel = (*Provider)(nil)

// Provider implements ports.ChatModel over an MCP sampling session.
type Provider struct {
	session   sampler
	name      string
	modelHint string
}

// NewProvider constructs an MCP-sampling ChatModel bound to the given server
// session. The session is the injection seam (§7.7): at runtime callers pass the
// live *mcp.ServerSession; tests pass a fake satisfying sampler. A nil session
// is accepted here but every Generate then fails loud with ErrNoSession —
// construction never panics, but the provider is inert until a session is wired,
// surfacing the misconfiguration at call time rather than masking it.
//
// name and modelHint are provenance labels only: name identifies the provider
// and modelHint is the best-effort model id reported before the client responds
// (the client's actual model is unknown until CreateMessage returns).
func NewProvider(session *mcp.ServerSession, name, modelHint string) *Provider {
	var s sampler
	// A typed-nil *mcp.ServerSession must not be stored as a non-nil sampler
	// interface, or the nil check in Generate would pass while the underlying
	// pointer is nil. Guard explicitly so a nil session yields a nil seam.
	if session != nil {
		s = session
	}
	return &Provider{session: s, name: name, modelHint: modelHint}
}

// newProviderWithSampler is the test seam: it injects an arbitrary sampler
// (the fake) without requiring a real *mcp.ServerSession. Unexported so the
// runtime API stays NewProvider(*mcp.ServerSession, ...).
func newProviderWithSampler(s sampler, name, modelHint string) *Provider {
	return &Provider{session: s, name: name, modelHint: modelHint}
}

// Name returns the provider's provenance label.
func (p *Provider) Name() string { return p.name }

// ModelHint returns the best-effort model id label this provider reports. The
// MCP client picks the real model at CreateMessage time, so this is only the
// hint supplied at construction (used to compose the "<algo>@<model>"
// provenance string upstream).
func (p *Provider) ModelHint() string { return p.modelHint }

// Generate sends prompt to the MCP client's sampling capability and returns the
// generated text. It builds a single user text message, dispatches it through
// the session via CreateMessage, and extracts the result's text content. It
// fails loud — never returning ("", nil) — when no session is wired
// (ErrNoSession), the prompt is blank, the client errors, returns a nil result,
// or returns empty content.
func (p *Provider) Generate(ctx context.Context, prompt string) (string, error) {
	if p == nil || p.session == nil {
		return "", ErrNoSession
	}
	if strings.TrimSpace(prompt) == "" {
		return "", fmt.Errorf("sampling: prompt is empty")
	}

	params := &mcp.CreateMessageParams{
		Messages: []*mcp.SamplingMessage{{
			Role:    mcp.Role("user"),
			Content: &mcp.TextContent{Text: prompt},
		}},
		MaxTokens: defaultMaxTokens,
	}

	result, err := p.session.CreateMessage(ctx, params)
	if err != nil {
		return "", fmt.Errorf("sampling: create message: %w", err)
	}
	if result == nil {
		return "", fmt.Errorf("sampling: client returned nil result")
	}

	text := textFromContent(result.Content)
	if strings.TrimSpace(text) == "" {
		return "", fmt.Errorf("sampling: client returned empty content")
	}
	return text, nil
}

// textFromContent extracts the text payload from an MCP sampling result's
// Content. Only TextContent carries a summary; other content kinds (image,
// audio) yield no text and are skipped.
func textFromContent(content mcp.Content) string {
	if tc, ok := content.(*mcp.TextContent); ok {
		return tc.Text
	}
	return ""
}
