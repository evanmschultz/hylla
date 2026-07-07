// Package algoregistry is the in-memory adapter implementing
// ports.AlgorithmRegistry per SPEC §2.11 "Rebuild Algorithm Registry
// specification". It is the first concrete AlgorithmRegistry adapter — a
// mutex-protected map keyed by Algorithm.Name() + "@" + Algorithm.Semver(),
// suitable for single-process Hylla deployments and as the substrate behind
// future persistence-backed adapters.
//
// Behavior contract matches ports.FakeAlgorithmRegistry (the production-tested
// reference): Register enforces algo.Validate() before storage, performs the
// SPEC §2.11 structural sentinel-ownership check via errors.Is on the full
// unwrap chain, and wraps registry-owned-sentinel violations into the CE-R6.4
// reformulated structural error using %v (NOT %w) so callers cannot unwrap
// back to the sentinel. Non-sentinel validation failures propagate raw per
// CE-F4 + drop_008 storage_fake.go precedent. Collision returns
// ports.ErrAlgoAlreadyRegistered; Resolve miss returns ports.ErrAlgoNotFound
// (never nil-without-error).
package algoregistry

import (
	"context"
	"errors"
	"fmt"
	"sync"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Registry is the in-memory ports.AlgorithmRegistry adapter. The internal
// store maps "<name>@<semver>" identity keys to executable ports.Algorithm
// values; the mutex protects all reads and writes per SPEC §1.1.17.
//
// Registry is safe to use across goroutines. Use New to construct — the
// zero-value Registry has a nil store map and will panic on Register; New
// initialises the map.
type Registry struct {
	// mu protects store for concurrent access. Register holds mu across the
	// collision check + store mutation; Resolve holds mu across the lookup.
	mu sync.Mutex

	// store maps Algorithm.Name() + "@" + Algorithm.Semver() to the stored
	// Algorithm. Populated by successful Register calls; consulted by
	// Resolve for hit/miss detection.
	store map[string]ports.Algorithm
}

// New returns a Registry ready for use as a ports.AlgorithmRegistry. The
// internal store map is initialised so callers can immediately exercise
// Register / Resolve without further setup.
func New() *Registry {
	return &Registry{store: make(map[string]ports.Algorithm)}
}

// Compile-time assertion that *Registry satisfies ports.AlgorithmRegistry.
var _ ports.AlgorithmRegistry = (*Registry)(nil)

// Register implements ports.AlgorithmRegistry. It enforces the SPEC §2.11
// sentinel-ownership invariant structurally per CE-C2 PATH X + CE-R6.4:
// concrete Algorithm.Validate() implementations MUST NOT return an error
// whose unwrap chain contains ports.ErrAlgoNotFound or
// ports.ErrAlgoAlreadyRegistered. Register checks via errors.Is which walks
// the entire chain — wrapped sentinels are caught — and wraps any violation
// into the CE-R6.4 reformulated structural error using %v (NOT %w) so
// callers cannot unwrap back to the original sentinel. Non-sentinel
// validation failures are returned raw verbatim per CE-F4 + drop_008
// storage_fake.go precedent.
//
// On (name, semver) collision against a previously registered Algorithm,
// Register returns ports.ErrAlgoAlreadyRegistered. The ctx parameter is
// accepted for interface compliance per SPEC §1.1.17 and is intentionally
// unused by this in-memory adapter — there is no I/O to cancel.
func (r *Registry) Register(_ context.Context, algo ports.Algorithm) error {
	// Step 1: structural self-validation + sentinel-ownership check. Runs
	// BEFORE lock acquisition so a panic in Validate() cannot leak the lock.
	if validateErr := algo.Validate(); validateErr != nil {
		// CE-C2 PATH X: registry-owned sentinels MUST NOT surface from a
		// concrete Algorithm.Validate(), wrapped or otherwise. errors.Is
		// walks the entire unwrap chain.
		if errors.Is(validateErr, ports.ErrAlgoNotFound) || errors.Is(validateErr, ports.ErrAlgoAlreadyRegistered) {
			// CE-R6.4: reformulated structural error. %v NOT %w so the
			// caller cannot unwrap back to the original sentinel.
			return fmt.Errorf(
				"algorithm: Register: %s@%s: concrete Algorithm.Validate returned an error in the registry-owned-sentinel chain (forbidden per SPEC §2.11): %v",
				algo.Name(), algo.Semver(), validateErr,
			)
		}
		// Non-sentinel validation failure: return raw per CE-F4 +
		// storage_fake.go precedent. Not stored.
		return validateErr
	}

	// Step 2: (name, semver) collision check + store mutation under the
	// mutex. Key format matches FakeAlgorithmRegistry verbatim.
	key := algo.Name() + "@" + algo.Semver()
	r.mu.Lock()
	defer r.mu.Unlock()
	if _, exists := r.store[key]; exists {
		return ports.ErrAlgoAlreadyRegistered
	}
	r.store[key] = algo
	return nil
}

// Resolve implements ports.AlgorithmRegistry. It looks up the Algorithm by
// (name, semver) identity under the mutex. On hit, the stored Algorithm is
// returned. On miss, Resolve returns (nil, ports.ErrAlgoNotFound) per the
// SPEC §2.11 fail-loud invariant — Resolve MUST NEVER return (nil, nil).
//
// The ctx parameter is accepted for interface compliance per SPEC §1.1.17
// and is intentionally unused by this in-memory adapter — there is no I/O
// to cancel.
func (r *Registry) Resolve(_ context.Context, name, semver string) (ports.Algorithm, error) {
	key := name + "@" + semver
	r.mu.Lock()
	defer r.mu.Unlock()
	if got, hit := r.store[key]; hit {
		return got, nil
	}
	return nil, ports.ErrAlgoNotFound
}
