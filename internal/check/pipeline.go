package check

import (
	"context"
	"encoding/json"
	"fmt"

	"github.com/evanmschultz/hylla/internal/lang"
	"github.com/hylla-io/bage/pkg/bage"
)

// Pipeline runs a fixed set of per-language Analyzers over an analysis corpus,
// collects their lang.Findings, validates each against the §6.12 falsifiable
// contract, and serializes the result to a minimal SARIF 2.1.0 document.
//
// The pipeline is deterministic: analyzers run in registration order, each
// analyzer's five check categories run in a fixed order (Lint, Vet, DeadCode,
// Leak, Security), and findings are emitted in production order. There is no
// LLM, no network access, and no provider-specific behaviour.
//
// Construct a Pipeline with NewPipeline; it carries no mutable state and is
// safe for concurrent Run calls as long as the underlying Analyzers are
// themselves concurrency-safe (the lang.Analyzer contract requires this).
type Pipeline struct {
	analyzers []lang.Analyzer
}

// NewPipeline returns a Pipeline that runs the supplied analyzers in the given
// order. It fails loud (SPEC §1.1.5) if any analyzer is nil — a nil entry is a
// caller programming error, not a recoverable runtime condition.
//
// Passing zero analyzers is permitted: a Pipeline with no analyzers produces an
// empty SARIF document (an empty run with no results), which is the correct
// degenerate behaviour for an empty check configuration.
func NewPipeline(analyzers ...lang.Analyzer) (*Pipeline, error) {
	for i, a := range analyzers {
		if a == nil {
			return nil, fmt.Errorf("check: NewPipeline: analyzer at index %d is nil", i)
		}
	}
	// Defensive copy: callers must not be able to mutate the analyzer set after
	// construction.
	cp := make([]lang.Analyzer, len(analyzers))
	copy(cp, analyzers)
	return &Pipeline{analyzers: cp}, nil
}

// NewPipelineFromRegistry constructs a Pipeline by resolving each lang in langs
// to its registered Analyzer via reg.Lookup, preserving the given order. It
// fails loud if reg is nil or if any lang has no registered Analyzer — an
// unconfigured language in the check set is a configuration error (§1.1.5),
// not a silent skip.
//
// This is the registry-driven entry point: the §6.12 check configuration names
// the languages in scope and the registry is the single source of truth that
// resolves each to its concrete Analyzer.
func NewPipelineFromRegistry(reg *lang.Registry, langs ...bage.Lang) (*Pipeline, error) {
	if reg == nil {
		return nil, fmt.Errorf("check: NewPipelineFromRegistry: registry must not be nil")
	}
	analyzers := make([]lang.Analyzer, 0, len(langs))
	for _, l := range langs {
		a, err := reg.Lookup(l)
		if err != nil {
			return nil, fmt.Errorf("check: NewPipelineFromRegistry: %w", err)
		}
		analyzers = append(analyzers, a)
	}
	return NewPipeline(analyzers...)
}

// Run executes every analyzer's five check categories over input, collects the
// findings, validates each against the §6.12 falsifiable contract, and returns
// the assembled SARIF log.
//
// Fail-loud contract: a Finding that fails Validate (empty Rule/Message/Reasons)
// aborts the run with a wrapped error — an invalid finding is a producer bug
// (§6.12: every finding must be explainable by construction), never silently
// dropped. A check method returning an error likewise aborts the run.
//
// ctx cancellation is honoured between check invocations and propagated into
// each check (the lang.Analyzer methods honour ctx.Done()).
func (p *Pipeline) Run(ctx context.Context, input lang.AnalysisInput) (SARIFLog, error) {
	results := make([]SARIFResult, 0)

	for _, a := range p.analyzers {
		if err := ctx.Err(); err != nil {
			return SARIFLog{}, fmt.Errorf("check: Pipeline.Run: cancelled before analyzer %q: %w", a.Name(), err)
		}

		checks := []struct {
			category string
			fn       func(context.Context, lang.AnalysisInput) ([]lang.Finding, error)
		}{
			{"lint", a.Lint},
			{"vet", a.Vet},
			{"dead-code", a.DeadCode},
			{"leak", a.Leak},
			{"security", a.Security},
		}

		for _, c := range checks {
			findings, err := c.fn(ctx, input)
			if err != nil {
				return SARIFLog{}, fmt.Errorf(
					"check: Pipeline.Run: analyzer %q check %q: %w", a.Name(), c.category, err)
			}
			for _, f := range findings {
				if verr := f.Validate(); verr != nil {
					return SARIFLog{}, fmt.Errorf(
						"check: Pipeline.Run: analyzer %q check %q produced an invalid finding: %w",
						a.Name(), c.category, verr)
				}
				results = append(results, findingToResult(f))
			}
		}
	}

	return SARIFLog{
		Schema:  sarifSchema,
		Version: sarifVersion,
		Runs: []SARIFRun{{
			Tool:    SARIFTool{Driver: SARIFDriver{Name: toolDriverName}},
			Results: results,
		}},
	}, nil
}

// RunJSON is a convenience wrapper around Run that marshals the resulting
// SARIFLog to indented JSON bytes. It is the serialization entry point for
// callers (e.g. the MCP skill layer) that surface SARIF as a document.
func (p *Pipeline) RunJSON(ctx context.Context, input lang.AnalysisInput) ([]byte, error) {
	log, err := p.Run(ctx, input)
	if err != nil {
		return nil, err
	}
	b, err := json.MarshalIndent(log, "", "  ")
	if err != nil {
		return nil, fmt.Errorf("check: Pipeline.RunJSON: marshal SARIF: %w", err)
	}
	return b, nil
}
