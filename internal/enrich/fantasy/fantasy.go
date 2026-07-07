// Package fantasy provides the API-key-direct enrichment adapter per SPEC §6.3
// and §7.7. It wraps a ports.ChatModel and satisfies ports.EnrichmentPort:
// Enrich builds a bottom-up summarization prompt from a NodeContext (the target
// node plus its already-enriched dep summaries and any SCC members) and routes
// it through the model's single-shot Generate.
//
// This is the WHY: the direct path is the API-key fallback that runs when the
// host supplies provider credentials rather than an MCP sampling session (the
// token-free path lives in internal/enrich/sampling). A composite selector
// (internal/enrich/composite) chooses between them; both satisfy the same
// EnrichmentPort so the scheduler never branches on backend.
//
// The package directory name is retained as "fantasy" for now (a later rename
// is out of scope); it no longer imports charm.land/fantasy.
package fantasy

import (
	"context"
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/ports"
)

// provenancePrefix labels EnrichResult.Provenance produced by this adapter,
// per the §4.1.1 "<algo>@<model>" auditability form. The model name is appended
// at Enrich time from the modelName threaded through NewAdapter (ports.ChatModel
// has no Model() accessor, so the provenance label is supplied at construction).
const provenancePrefix = "enrich-fantasy-direct"

// Adapter is the API-key-direct EnrichmentPort. It owns a ports.ChatModel and
// turns NodeContexts into summaries via single-shot Generate.
type Adapter struct {
	model     ports.ChatModel
	modelName string
}

// NewAdapter constructs a direct enrichment adapter around the given chat model.
// modelName is the provenance label appended after provenancePrefix to form the
// §4.1.1 "<algo>@<model>" string — ports.ChatModel exposes no Model() accessor,
// so the caller threads the model identifier explicitly. A nil model is rejected
// loudly — an adapter with no backing model could only ever produce empty
// summaries, which §7.7 forbids.
func NewAdapter(model ports.ChatModel, modelName string) (*Adapter, error) {
	if model == nil {
		return nil, fmt.Errorf("fantasy enrichment: chat model is nil")
	}
	return &Adapter{model: model, modelName: modelName}, nil
}

// Available is the §1.1.20 fail-loud capability probe. It returns a non-nil
// error when no model is wired, letting the scheduler refuse loudly before
// dispatching any enrichment unit.
func (a *Adapter) Available(_ context.Context) error {
	if a == nil || a.model == nil {
		return fmt.Errorf("fantasy enrichment: no language model wired")
	}
	return nil
}

// Enrich produces the bottom-up summary for one enrichment unit. It builds a
// prompt from the NodeContext, calls the model's single-shot Generate, and maps
// the response text into an EnrichResult. It fails loud — never an empty
// summary — when the model is missing, Generate errors, or the response carries
// no text.
func (a *Adapter) Enrich(ctx context.Context, nc ports.NodeContext) (ports.EnrichResult, error) {
	if a == nil || a.model == nil {
		return ports.EnrichResult{}, fmt.Errorf("fantasy enrichment: no language model wired")
	}

	prompt := buildPrompt(nc)
	text, err := a.model.Generate(ctx, prompt)
	if err != nil {
		return ports.EnrichResult{}, fmt.Errorf("fantasy enrichment: generate: %w", err)
	}

	summary := strings.TrimSpace(text)
	if summary == "" {
		return ports.EnrichResult{}, fmt.Errorf("fantasy enrichment: empty summary from model")
	}

	return ports.EnrichResult{
		Summary:    summary,
		Provenance: fmt.Sprintf("%s@%s", provenancePrefix, a.modelName),
	}, nil
}

// buildPrompt assembles the bottom-up summarization prompt from a NodeContext.
// It always names the target node; when the unit collapses an SCC it lists every
// member (§6.3 cycle collapse), and it appends already-enriched dep summaries as
// the bottom-up context the model summarizes on top of.
//
// Empty dep summaries are NO LONGER silently dropped: the scheduler's §6.3
// grounding gate (internal/enrich.containmentComplete) now guarantees that every
// CONTAINMENT child was summarized first, so a dep summary that arrives empty is
// a genuine signal — listing it as "(no summary available)" keeps the model
// honest rather than hiding a gap. The prompt closes with an explicit grounding
// DIRECTIVE: the summary MUST be grounded in EVERY listed dependency summary, so
// a parent never summarizes in ignorance of a child it contains.
func buildPrompt(nc ports.NodeContext) string {
	var b strings.Builder
	b.WriteString("Summarize the following code/doc node for a knowledge graph.\n\n")
	b.WriteString("Node: ")
	b.WriteString(nodeLabel(nc.Node))
	b.WriteString("\n")

	if len(nc.SCCMembers) > 1 {
		b.WriteString("\nThis node is part of a dependency cycle; summarize these members together:\n")
		for _, m := range nc.SCCMembers {
			b.WriteString("- ")
			b.WriteString(nodeLabel(m))
			b.WriteString("\n")
		}
	}

	if len(nc.DepSummaries) > 0 {
		b.WriteString("\nDependency summaries (already enriched, bottom-up context):\n")
		for _, s := range nc.DepSummaries {
			s = strings.TrimSpace(s)
			b.WriteString("- ")
			if s == "" {
				// Do NOT drop the entry: an empty dep summary is a real gap the
				// model should see, not silently hide.
				b.WriteString("(no summary available)")
			} else {
				b.WriteString(s)
			}
			b.WriteString("\n")
		}
		b.WriteString("\nGrounding requirement: your summary MUST be grounded in EVERY dependency " +
			"summary listed above — account for ALL of them, never ignore one.\n")
	}

	b.WriteString("\nProduce a concise summary of what this node does and how it relates to its dependencies.")
	return b.String()
}

// nodeLabel renders a short identifying label for a node, preferring its ID and
// falling back to its kind. It reads only stable NodeCore fields so the prompt
// never depends on optional extension structs that may be nil.
func nodeLabel(n ports.Node) string {
	id := strings.TrimSpace(n.Core.ID)
	kind := strings.TrimSpace(n.Core.Kind)
	switch {
	case id != "" && kind != "":
		return fmt.Sprintf("%s (%s)", id, kind)
	case id != "":
		return id
	case kind != "":
		return kind
	default:
		return "<unidentified node>"
	}
}
