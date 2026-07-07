package lang

import (
	"context"
	"fmt"
	"sync"

	"github.com/hylla-io/bage/pkg/bage"
)

// Registry maps a bage.Lang key to a registered Analyzer. The zero value is
// ready to use after construction via NewRegistry. All methods are safe for
// concurrent use.
//
// Design rationale: the Registry is intentionally a value-type struct (not a
// global) so callers can construct test registries in isolation. A package-level
// DefaultRegistry is provided as the production singleton.
type Registry struct {
	mu        sync.RWMutex
	analyzers map[bage.Lang]Analyzer
}

// NewRegistry returns an empty, initialised Registry.
func NewRegistry() *Registry {
	return &Registry{analyzers: make(map[bage.Lang]Analyzer)}
}

// DefaultRegistry is the production singleton Registry. Call Register on it
// at init() time from each per-language adapter package.
var DefaultRegistry = NewRegistry()

// Register adds a into the registry keyed by a.Lang(). It returns an error
// if an Analyzer for the same Lang is already registered, or if a is nil or
// reports bage.LangUnknown.
//
// Fail-loud contract (SPEC §1.1.5): unknown / duplicate entries are always
// errors; callers MUST check the returned error.
func (r *Registry) Register(a Analyzer) error {
	if a == nil {
		return fmt.Errorf("lang: Register: nil Analyzer")
	}
	lang := a.Lang()
	if lang == bage.LangUnknown {
		return fmt.Errorf("lang: Register: Analyzer %q reported LangUnknown; register only with a known language", a.Name())
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	if _, exists := r.analyzers[lang]; exists {
		return fmt.Errorf("lang: Register: Analyzer already registered for lang %q", lang)
	}
	r.analyzers[lang] = a
	return nil
}

// Lookup returns the Analyzer registered for lang, or an error if none is
// registered. Fail-loud: an unknown lang is always an error; callers must
// handle the error rather than receiving a silent nil.
func (r *Registry) Lookup(lang bage.Lang) (Analyzer, error) {
	if lang == bage.LangUnknown {
		return nil, fmt.Errorf("lang: Lookup: LangUnknown has no registered Analyzer")
	}
	r.mu.RLock()
	defer r.mu.RUnlock()
	a, ok := r.analyzers[lang]
	if !ok {
		return nil, fmt.Errorf("lang: Lookup: no Analyzer registered for lang %q", lang)
	}
	return a, nil
}

// LangForPath is a convenience wrapper around bage.LangForPath that returns
// the Analyzer registered for the language inferred from filePath. It errors
// on unregistered languages; the caller decides whether to skip or fail.
func (r *Registry) LangForPath(filePath string) (Analyzer, error) {
	lang := bage.LangForPath(filePath)
	return r.Lookup(lang)
}

// NoopAnalyzer is a compile-time-verifiable, do-nothing Analyzer. It is
// provided as a wiring proof: callers can register it for any known Lang to
// confirm the registry contract end-to-end before concrete adapters land.
// Each check method returns nil findings and nil error (zero-cost pass).
type NoopAnalyzer struct {
	lang bage.Lang
	name string
}

// NewNoopAnalyzer returns a NoopAnalyzer for the given lang and name.
// lang must not be LangUnknown; name must be non-empty.
func NewNoopAnalyzer(lang bage.Lang, name string) (*NoopAnalyzer, error) {
	if lang == bage.LangUnknown {
		return nil, fmt.Errorf("lang: NewNoopAnalyzer: lang must not be LangUnknown")
	}
	if name == "" {
		return nil, fmt.Errorf("lang: NewNoopAnalyzer: name must be non-empty")
	}
	return &NoopAnalyzer{lang: lang, name: name}, nil
}

// Ensure NoopAnalyzer satisfies the Analyzer interface at compile time.
var _ Analyzer = (*NoopAnalyzer)(nil)

// Lang implements Analyzer.
func (n *NoopAnalyzer) Lang() bage.Lang { return n.lang }

// Name implements Analyzer.
func (n *NoopAnalyzer) Name() string { return n.name }

// Lint implements Analyzer (noop).
func (n *NoopAnalyzer) Lint(_ context.Context, _ AnalysisInput) ([]Finding, error) {
	return nil, nil
}

// Vet implements Analyzer (noop).
func (n *NoopAnalyzer) Vet(_ context.Context, _ AnalysisInput) ([]Finding, error) {
	return nil, nil
}

// DeadCode implements Analyzer (noop).
func (n *NoopAnalyzer) DeadCode(_ context.Context, _ AnalysisInput) ([]Finding, error) {
	return nil, nil
}

// Leak implements Analyzer (noop).
func (n *NoopAnalyzer) Leak(_ context.Context, _ AnalysisInput) ([]Finding, error) {
	return nil, nil
}

// Security implements Analyzer (noop).
func (n *NoopAnalyzer) Security(_ context.Context, _ AnalysisInput) ([]Finding, error) {
	return nil, nil
}
