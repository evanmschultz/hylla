// Package ports declares the rebuild's language-agnostic port interfaces.
// See algorithm.go for the AlgorithmRegistry + Algorithm contracts and the
// associated DTO types this fake satisfies.
package ports

import (
	"context"
	"errors"
	"fmt"
	"sync"
)

// AlgorithmRegisterCall records a single Register invocation on a
// FakeAlgorithmRegistry. It captures the Algorithm passed by the caller.
type AlgorithmRegisterCall struct {
	// Algo is the Algorithm passed to Register. Recorded only when
	// algo.Validate() passes the sentinel-ownership structural check AND
	// passes the collision check — failure branches do NOT record.
	Algo Algorithm
}

// AlgorithmResolveCall records a single Resolve invocation on a
// FakeAlgorithmRegistry. It captures the (name, semver) pair passed by the
// caller.
type AlgorithmResolveCall struct {
	// Name is the algorithm identity passed to Resolve.
	Name string

	// Semver is the algorithm version passed to Resolve.
	Semver string
}

// FakeAlgorithmRegistry is a configurable test double for AlgorithmRegistry.
// It is safe to use in package ports (not ports_test) so that service-layer
// test packages can import it directly without a circular dependency. Tests
// set per-method behavior knobs before calling the corresponding method; the
// fake returns them verbatim subject to the validation + collision rules
// documented below.
//
// Register behavior (CE-C2 PATH X + CE-R6.4 — load-bearing):
//   - Step 1: invoke algo.Validate(). If non-nil, perform a STRUCTURAL
//     sentinel-ownership check via errors.Is, which walks the entire unwrap
//     chain. If errors.Is(validateErr, ErrAlgoNotFound) OR
//     errors.Is(validateErr, ErrAlgoAlreadyRegistered) returns true, Register
//     wraps the violation into the CE-R6.4 reformulated structural error
//     using %v (NOT %w) so callers cannot unwrap back to the original
//     sentinel. Otherwise Register returns the raw validateErr verbatim
//     (matching the drop_008 storage_fake.go precedent for non-sentinel
//     validation failures). The call is NOT recorded in either branch.
//   - Step 2: perform (name, semver) collision check against the in-memory
//     store keyed by Algorithm.Name() + "@" + Algorithm.Semver(). On
//     collision, return ErrAlgoAlreadyRegistered (not recorded).
//   - Step 3: record the call under mu.Lock and store the Algorithm.
//   - Step 4: return RegisterErr (nil-by-default).
//
// Resolve behavior: looks up (name, semver) in the in-memory store. On miss,
// returns ErrAlgoNotFound. When ResolveErr is set, ResolveErr takes
// precedence over the lookup — the configured error is returned and
// ResolveResult is returned if non-nil, else nil. The call is always
// recorded under mu.Lock regardless of outcome.
//
// Concurrent-safety: all mutating operations hold mu.Lock before mutating
// the store, RegisterCalls, or ResolveCalls slices. FakeAlgorithmRegistry is
// safe to use across goroutines per SPEC §1.1.17.
//
// Authoritative source: SPEC §2.11 "Rebuild Algorithm Registry specification".
type FakeAlgorithmRegistry struct {
	// Behavior knobs — set by tests to control return values.

	// RegisterErr is returned by Register AFTER algo.Validate() passes the
	// sentinel-ownership structural check AND the (name, semver) collision
	// check passes. Nil means success. When non-nil, the call IS still
	// recorded (validation + collision both passed; the failure is a
	// post-storage error, not a validation error).
	RegisterErr error

	// ResolveResult is returned by Resolve when ResolveErr is nil AND the
	// store lookup misses (i.e. ResolveResult is used as a fallback). When
	// the store hits, the stored Algorithm is returned. When ResolveErr is
	// non-nil, ResolveResult is paired with ResolveErr per the precedence
	// rule documented in the struct comment.
	ResolveResult Algorithm

	// ResolveErr is returned by Resolve. Set to ErrAlgoNotFound to exercise
	// the sentinel-error path; errors.Is(err, ErrAlgoNotFound) will return
	// true.
	ResolveErr error

	// Call recording — inspect after the call to assert what was received.

	// RegisterCalls records every Register invocation that passed both the
	// sentinel-ownership structural check AND the (name, semver) collision
	// check. Failed branches (validation failure, sentinel-ownership wrap,
	// collision) are NOT recorded.
	RegisterCalls []AlgorithmRegisterCall

	// ResolveCalls records every Resolve invocation regardless of outcome.
	ResolveCalls []AlgorithmResolveCall

	// store is the internal (name@semver) -> Algorithm map populated by
	// successful Register calls. Used for collision detection on Register
	// and for hit detection on Resolve. Guarded by mu.
	store map[string]Algorithm

	// mu protects store, RegisterCalls, and ResolveCalls for concurrent
	// access.
	mu sync.Mutex
}

// NewFakeAlgorithmRegistry returns a FakeAlgorithmRegistry ready for use as
// an AlgorithmRegistry. The internal store is initialised so callers can
// immediately exercise Register / Resolve. All Err knobs default nil (success
// path); set them in tests to control return values.
func NewFakeAlgorithmRegistry() *FakeAlgorithmRegistry {
	return &FakeAlgorithmRegistry{store: make(map[string]Algorithm)}
}

// Compile-time assertion that *FakeAlgorithmRegistry satisfies AlgorithmRegistry.
var _ AlgorithmRegistry = (*FakeAlgorithmRegistry)(nil)

// Register implements AlgorithmRegistry. It enforces the SPEC §2.11
// sentinel-ownership invariant structurally per CE-C2 PATH X + CE-R6.4:
// concrete Algorithm.Validate() implementations MUST NOT return an error
// whose unwrap chain contains ErrAlgoNotFound or ErrAlgoAlreadyRegistered.
// Register checks via errors.Is which walks the entire chain — wrapped
// sentinels are caught — and wraps any violation into the CE-R6.4
// reformulated structural error using %v (NOT %w) so callers cannot unwrap
// back to the original sentinel. Non-sentinel validation failures are
// returned raw verbatim per CE-F4 + drop_008 storage_fake.go precedent.
func (f *FakeAlgorithmRegistry) Register(_ context.Context, algo Algorithm) error {
	// Step 1: structural self-validation + sentinel-ownership check.
	if validateErr := algo.Validate(); validateErr != nil {
		// CE-C2 PATH X: registry-owned sentinels MUST NOT surface from a
		// concrete Algorithm.Validate(), wrapped or otherwise. errors.Is
		// walks the entire unwrap chain.
		if errors.Is(validateErr, ErrAlgoNotFound) || errors.Is(validateErr, ErrAlgoAlreadyRegistered) {
			// CE-R6.4: reformulated structural error. %v NOT %w so the
			// caller cannot unwrap back to the original sentinel.
			return fmt.Errorf(
				"algorithm: Register: %s@%s: concrete Algorithm.Validate returned an error in the registry-owned-sentinel chain (forbidden per SPEC §2.11): %v",
				algo.Name(), algo.Semver(), validateErr,
			)
		}
		// Non-sentinel validation failure: return raw per CE-F4 +
		// storage_fake.go precedent. NOT recorded.
		return validateErr
	}

	// Step 2: (name, semver) collision check.
	key := algo.Name() + "@" + algo.Semver()
	f.mu.Lock()
	if _, exists := f.store[key]; exists {
		f.mu.Unlock()
		return ErrAlgoAlreadyRegistered
	}

	// Step 3: record + store.
	f.RegisterCalls = append(f.RegisterCalls, AlgorithmRegisterCall{Algo: algo})
	f.store[key] = algo
	f.mu.Unlock()

	// Step 4: return configured RegisterErr (nil by default).
	return f.RegisterErr
}

// Resolve implements AlgorithmRegistry. It always records the call, then
// returns the configured (ResolveResult, ResolveErr) pair per the precedence
// rule documented on the FakeAlgorithmRegistry struct. When ResolveErr is
// nil, Resolve consults the internal store populated by Register; on miss it
// falls back to ResolveResult if set, else returns ErrAlgoNotFound.
func (f *FakeAlgorithmRegistry) Resolve(_ context.Context, name, semver string) (Algorithm, error) {
	f.mu.Lock()
	f.ResolveCalls = append(f.ResolveCalls, AlgorithmResolveCall{Name: name, Semver: semver})

	// When an explicit error is configured, ResolveErr takes precedence over
	// the store lookup. ResolveResult is still surfaced alongside the error
	// when set so tests can verify both fields independently.
	if f.ResolveErr != nil {
		err := f.ResolveErr
		result := f.ResolveResult
		f.mu.Unlock()
		if result != nil {
			return result, err
		}
		return nil, err
	}

	// Consult the in-memory store first; fall back to ResolveResult; finally
	// the ErrAlgoNotFound sentinel on miss.
	key := name + "@" + semver
	if got, hit := f.store[key]; hit {
		f.mu.Unlock()
		return got, nil
	}
	if f.ResolveResult != nil {
		result := f.ResolveResult
		f.mu.Unlock()
		return result, nil
	}
	f.mu.Unlock()
	return nil, ErrAlgoNotFound
}

// FakeAlgorithm is a configurable test double for the Algorithm interface. It
// is the companion fake to FakeAlgorithmRegistry — tests construct
// FakeAlgorithm values, configure their identity + Validate / Run behavior,
// and pass them to FakeAlgorithmRegistry.Register.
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
	// FakeAlgorithmRegistry.Register CE-C2 PATH X structural wrap.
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
