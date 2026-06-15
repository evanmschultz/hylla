// Package sampling provides a token-free MCP-sampling enrichment provider per
// SPEC §7.7. It implements the Fantasy provider/language-model interfaces by
// delegating Generate to an MCP client's sampling capability
// (sampling/createMessage), so Hylla can enrich graph nodes without ever
// holding an LLM API key — the MCP client (the user's host) supplies the model.
//
// This is the WHY: the §7.7 "token-free" mode routes every LLM call back
// through the connected MCP client via (*mcp.ServerSession).CreateMessage. The
// fantasy-direct adapter (internal/enrich/fantasy) is the API-key fallback; a
// composite selector (internal/enrich/composite) picks between them. Only
// single-shot Generate is supported — streaming and structured-object modes
// fail loud with ErrSamplingUnsupported, because MCP sampling is a one-shot
// request/response with no streaming or schema-enforcement surface.
package sampling

import (
	"context"
	"errors"
	"fmt"
	"strings"

	fantasyai "charm.land/fantasy"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

// ErrSamplingUnsupported is the typed sentinel returned by the streaming and
// structured-object methods. MCP sampling is single-shot (one
// CreateMessageParams in, one CreateMessageResult out) with no streaming or
// JSON-schema enforcement, so Stream/GenerateObject/StreamObject cannot be
// honored. Callers branch on this with errors.Is rather than string-matching.
var ErrSamplingUnsupported = errors.New("sampling: streaming and structured-object generation are unsupported; sampling is single-shot only")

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

// defaultMaxTokens bounds the sampling request when the Fantasy Call does not
// specify MaxOutputTokens. CreateMessageParams.MaxTokens is required by the MCP
// schema, so a positive default avoids requesting zero tokens (which a client
// would reject or treat as "no output").
const defaultMaxTokens int64 = 2048

// Provider is the MCP-sampling-backed Fantasy provider. It implements
// fantasy.Provider; its single LanguageModel routes Generate through the
// injected sampling session.
type Provider struct {
	session   sampler
	name      string
	modelHint string
}

// NewProvider constructs an MCP-sampling Fantasy provider bound to the given
// server session. The session is the injection seam (§7.7): at runtime callers
// pass the live *mcp.ServerSession; tests pass a fake satisfying sampler. A nil
// session is accepted here but every Generate then fails loud with ErrNoSession
// — construction never panics, but the provider is inert until a session is
// wired, surfacing the misconfiguration at call time rather than masking it.
//
// name labels the provider (Provider.Name / LanguageModel.Provider); modelHint
// is the model identifier reported by LanguageModel.Model before the client
// responds (the client's actual model is unknown until CreateMessage returns).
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

// Name returns the provider's label, satisfying fantasy.Provider.
func (p *Provider) Name() string { return p.name }

// LanguageModel returns the sampling-backed model. modelID is accepted for
// interface conformance but ignored: the model is chosen by the MCP client at
// CreateMessage time, not selected here. Returns ErrNoSession when no session
// is wired so the caller fails loud rather than receiving an inert model.
func (p *Provider) LanguageModel(_ context.Context, _ string) (fantasyai.LanguageModel, error) {
	if p.session == nil {
		return nil, ErrNoSession
	}
	return &languageModel{provider: p}, nil
}

// languageModel implements fantasy.LanguageModel by mapping a Fantasy Call to
// an MCP CreateMessageParams, invoking the session, and mapping the result
// back to a *fantasy.Response. It is single-shot only.
type languageModel struct {
	provider *Provider
}

// Generate maps the Call's prompt to an mcp.CreateMessageParams, dispatches it
// through the sampling session, and maps the *mcp.CreateMessageResult back to a
// *fantasy.Response (text content + finish reason). It fails loud — never an
// empty summary — when no session is wired or the client returns empty content.
func (m *languageModel) Generate(ctx context.Context, call fantasyai.Call) (*fantasyai.Response, error) {
	if m.provider == nil || m.provider.session == nil {
		return nil, ErrNoSession
	}

	messages, systemPrompt := messagesFromPrompt(call.Prompt)
	if len(messages) == 0 {
		return nil, fmt.Errorf("sampling: prompt has no user/assistant text content")
	}

	params := &mcp.CreateMessageParams{
		Messages:     messages,
		SystemPrompt: systemPrompt,
		MaxTokens:    maxTokensFromCall(call),
	}
	if call.Temperature != nil {
		params.Temperature = *call.Temperature
	}

	result, err := m.provider.session.CreateMessage(ctx, params)
	if err != nil {
		return nil, fmt.Errorf("sampling: create message: %w", err)
	}
	if result == nil {
		return nil, fmt.Errorf("sampling: client returned nil result")
	}

	text := textFromContent(result.Content)
	if strings.TrimSpace(text) == "" {
		return nil, fmt.Errorf("sampling: client returned empty content")
	}

	return &fantasyai.Response{
		Content:      fantasyai.ResponseContent{fantasyai.TextContent{Text: text}},
		FinishReason: finishReasonFromStopReason(result.StopReason),
	}, nil
}

// Stream is unsupported: MCP sampling has no streaming surface. Returns
// ErrSamplingUnsupported so callers fail loud.
func (m *languageModel) Stream(context.Context, fantasyai.Call) (fantasyai.StreamResponse, error) {
	return nil, ErrSamplingUnsupported
}

// GenerateObject is unsupported: MCP sampling has no schema-enforcement surface.
func (m *languageModel) GenerateObject(context.Context, fantasyai.ObjectCall) (*fantasyai.ObjectResponse, error) {
	return nil, ErrSamplingUnsupported
}

// StreamObject is unsupported: neither streaming nor object generation exists in
// MCP sampling.
func (m *languageModel) StreamObject(context.Context, fantasyai.ObjectCall) (fantasyai.ObjectStreamResponse, error) {
	return nil, ErrSamplingUnsupported
}

// Provider returns the owning provider's name, satisfying fantasy.LanguageModel.
func (m *languageModel) Provider() string { return m.provider.name }

// Model returns the configured model hint. The MCP client picks the real model,
// so this is a best-effort label reported before CreateMessage responds.
func (m *languageModel) Model() string { return m.provider.modelHint }

// messagesFromPrompt converts a Fantasy Prompt into MCP sampling messages plus a
// collected system prompt. System-role messages are concatenated into the
// CreateMessageParams.SystemPrompt field (MCP sampling carries the system prompt
// out-of-band, not as a message), while user/assistant text parts become
// SamplingMessages. Non-text parts are skipped — sampling here is text-only.
func messagesFromPrompt(prompt fantasyai.Prompt) ([]*mcp.SamplingMessage, string) {
	var messages []*mcp.SamplingMessage
	var system []string
	for _, msg := range prompt {
		text := strings.TrimSpace(messageText(msg))
		if text == "" {
			continue
		}
		if msg.Role == fantasyai.MessageRoleSystem {
			system = append(system, text)
			continue
		}
		messages = append(messages, &mcp.SamplingMessage{
			Role:    roleFromMessageRole(msg.Role),
			Content: &mcp.TextContent{Text: text},
		})
	}
	return messages, strings.Join(system, "\n\n")
}

// messageText concatenates the text parts of one Fantasy message, joining
// multiple parts with newlines. Non-text parts (files, tool calls) are ignored.
func messageText(msg fantasyai.Message) string {
	parts := make([]string, 0, len(msg.Content))
	for _, part := range msg.Content {
		textPart, ok := fantasyai.AsMessagePart[fantasyai.TextPart](part)
		if !ok {
			continue
		}
		if textPart.Text == "" {
			continue
		}
		parts = append(parts, textPart.Text)
	}
	return strings.Join(parts, "\n")
}

// roleFromMessageRole maps a Fantasy message role to an MCP sampling role. MCP
// sampling only distinguishes user and assistant; any non-assistant role maps to
// "user" (the common case for enrichment prompts).
func roleFromMessageRole(role fantasyai.MessageRole) mcp.Role {
	if role == fantasyai.MessageRoleAssistant {
		return mcp.Role("assistant")
	}
	return mcp.Role("user")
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

// maxTokensFromCall returns the Call's MaxOutputTokens when positive, else the
// package default. CreateMessageParams.MaxTokens is a required field, so a
// positive value is always supplied.
func maxTokensFromCall(call fantasyai.Call) int64 {
	if call.MaxOutputTokens != nil && *call.MaxOutputTokens > 0 {
		return *call.MaxOutputTokens
	}
	return defaultMaxTokens
}

// finishReasonFromStopReason maps an MCP stop reason onto a Fantasy
// FinishReason. The MCP schema's standard values ("endTurn", "stopSequence",
// "maxTokens", "toolUse") are translated; an unknown/empty reason maps to
// FinishReasonStop because a non-empty result implies a completed turn.
func finishReasonFromStopReason(reason string) fantasyai.FinishReason {
	switch reason {
	case "maxTokens":
		return fantasyai.FinishReasonLength
	case "toolUse":
		return fantasyai.FinishReasonToolCalls
	case "endTurn", "stopSequence", "":
		return fantasyai.FinishReasonStop
	default:
		return fantasyai.FinishReasonStop
	}
}
