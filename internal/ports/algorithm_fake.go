// Package ports declares the rebuild's language-agnostic port interfaces.
// See algorithm.go for the AlgorithmRegistry + Algorithm contracts and the
// associated DTO types this fake satisfies.
package ports

import (
	"context"
	"sync"
)

// FakeAlgorithm is a configurable test double for the Algorithm interface. It
// is the canned-data companion for tests that need to construct Algorithm
// values and pass them to a real AlgorithmRegistry adapter (e.g.
// algoregistry.Registry). Tests construct FakeAlgorithm values, configure
// their identity + Validate / Run behavior, and pass them to Register.
//
// Validate precedence (CE-C5 — load-bearing): when ValidateErr is non-nil,
// Validate returns ValidateErr DIRECTLY without consulting EntryValue. When
// ValidateErr is nil, Validate delegates to EntryValue.Validate(). This
// means ValidateErr takes ABSOLUTE precedence over any structural problem
// recorded in EntryValue — tests that want to assert EntryValue-driven
// validation must leave ValidateErr nil. This contract is asserted by the
// `precedence_ValidateErr_over_invalid_Entry` sub-test in droplet_10_3.
//
// Run behavior: every Run invocation is recorded in RunCalls under
// mu.Lock; the configured (RunResult, RunErr) pair is returned verbatim.
//
// Concurrent-safety: Run holds mu.Lock before mutating RunCalls. Tests that
// exercise concurrent Register + Run on the same FakeAlgorithm rely on this
// guarantee per SPEC §1.1.17.
//
// Authoritative source: SPEC §2.11.
type FakeAlgorithm struct {
	// NameValue is the algorithm identity returned by Name().
	NameValue string

	// SemverValue is the algorithm version returned by Semver().
	SemverValue string

	// OutputModeValue is the dispatch mode returned by OutputMode().
	OutputModeValue AlgorithmOutputMode

	// EntryValue is the AlgorithmEntry returned by Entry() and consulted by
	// Validate() when ValidateErr is nil.
	EntryValue AlgorithmEntry

	// ValidateErr, when non-nil, is returned by Validate() with ABSOLUTE
	// precedence over EntryValue.Validate(). Set to a custom error to
	// exercise the raw-return path; set to a registry-owned sentinel
	// (ErrAlgoNotFound / ErrAlgoAlreadyRegistered) to exercise the
	// algoregistry.Registry.Register CE-C2 PATH X structural wrap.
	ValidateErr error

	// RunResult is returned by Run when RunErr is nil.
	RunResult AlgorithmOutput

	// RunErr is returned by Run. Nil means success.
	RunErr error

	// RunCalls records every AlgorithmInput passed to Run in order. Always
	// recorded under mu.Lock regardless of RunErr.
	RunCalls []AlgorithmInput

	// mu protects RunCalls for concurrent access.
	mu sync.Mutex
}

// NewFakeAlgorithm returns a FakeAlgorithm pre-configured with a coherent
// 8-field EntryValue so callers can invoke Register without first hand-
// authoring an AlgorithmEntry. Defaults:
//   - Name + Semver: as passed.
//   - OutputMode: AlgorithmOutputModeNA (literal "N/A" per CE-C1; non-LLM).
//   - ModelKeypath: "" (legal because OutputMode is NA per CE-FF2 PATH A).
//   - Replayable: ptr-to-true (Validate rejects nil per §4.3.3:720).
//   - AlgoMetadata: nil (open key/value bag; nil is legal).
//   - DeprecatedAt: nil (active entry).
//   - ReplacementVersion: "" (no replacement named).
//
// Tests override individual fields on the returned FakeAlgorithm to exercise
// failure paths.
func NewFakeAlgorithm(name, semver string) *FakeAlgorithm {
	t := true
	return &FakeAlgorithm{
		NameValue:       name,
		SemverValue:     semver,
		OutputModeValue: AlgorithmOutputModeNA,
		EntryValue: AlgorithmEntry{
			Name:               name,
			Semver:             semver,
			OutputMode:         AlgorithmOutputModeNA,
			ModelKeypath:       "",
			Replayable:         &t,
			AlgoMetadata:       nil,
			DeprecatedAt:       nil,
			ReplacementVersion: "",
		},
	}
}

// Compile-time assertion that *FakeAlgorithm satisfies Algorithm.
var _ Algorithm = (*FakeAlgorithm)(nil)

// Name implements Algorithm. Returns NameValue verbatim.
func (f *FakeAlgorithm) Name() string { return f.NameValue }

// Semver implements Algorithm. Returns SemverValue verbatim.
func (f *FakeAlgorithm) Semver() string { return f.SemverValue }

// OutputMode implements Algorithm. Returns OutputModeValue verbatim.
func (f *FakeAlgorithm) OutputMode() AlgorithmOutputMode { return f.OutputModeValue }

// Entry implements Algorithm. Returns EntryValue verbatim.
func (f *FakeAlgorithm) Entry() AlgorithmEntry { return f.EntryValue }

// Validate implements Algorithm. Per the CE-C5 precedence contract documented
// on the FakeAlgorithm struct, ValidateErr takes ABSOLUTE precedence: when
// non-nil it is returned directly without consulting EntryValue. Only when
// ValidateErr is nil does Validate delegate to EntryValue.Validate().
func (f *FakeAlgorithm) Validate() error {
	if f.ValidateErr != nil {
		return f.ValidateErr
	}
	return f.EntryValue.Validate()
}

// Run implements Algorithm. It records the input under mu.Lock, then returns
// the configured (RunResult, RunErr) pair verbatim. The ctx parameter is
// intentionally ignored beyond the interface signature — this is a test
// double, not a real algorithm runner.
func (f *FakeAlgorithm) Run(_ context.Context, in AlgorithmInput) (AlgorithmOutput, error) {
	f.mu.Lock()
	f.RunCalls = append(f.RunCalls, in)
	f.mu.Unlock()
	if f.RunErr != nil {
		return AlgorithmOutput{}, f.RunErr
	}
	return f.RunResult, nil
}
