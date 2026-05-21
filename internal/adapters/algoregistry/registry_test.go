// Package algoregistry tests verify the in-memory AlgorithmRegistry adapter
// satisfies SPEC §2.11 invariants. Test patterns mirror the
// FakeAlgorithmRegistry precedent in internal/ports/algorithm_test.go: same
// validAlgorithm baseline, same matrix shape for the validation branch, same
// CE-C2 PATH X + CE-R6.4 structural-wrap assertions, same SPEC §1.1.17
// concurrent-safety harness. Tests live in package algoregistry_test to
// exercise only the exported surface (New / Register / Resolve) — the
// concrete adapter has no test-only knobs beyond the port methods.
package algoregistry_test

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"sync"
	"testing"

	"github.com/evanmschultz/hylla/internal/adapters/algoregistry"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Compile-time interface-satisfaction assertion. Mirrors the analogous
// declaration in internal/ports/algorithm_test.go — drift between
// *algoregistry.Registry and ports.AlgorithmRegistry fails the build without
// requiring a test run.
var _ ports.AlgorithmRegistry = (*algoregistry.Registry)(nil)

// boolPtr returns a *bool pointing at b. Used to populate
// AlgorithmEntry.Replayable, which is pointer-to-bool per SPEC §4.3.3:720.
func boolPtr(b bool) *bool { return &b }

// validAlgorithmEntry returns a well-formed 8-field AlgorithmEntry suitable
// as the baseline for matrix-driven tests. Mirrors the same-named helper in
// internal/ports/algorithm_test.go so concrete-adapter cases stay
// structurally aligned with the FakeAlgorithmRegistry precedent.
func validAlgorithmEntry() ports.AlgorithmEntry {
	return ports.AlgorithmEntry{
		Name:               "embedding-cosine",
		Semver:             "v0.4.0",
		OutputMode:         ports.AlgorithmOutputModeObject,
		ModelKeypath:       "models.embedder",
		Replayable:         boolPtr(true),
		AlgoMetadata:       nil,
		DeprecatedAt:       nil,
		ReplacementVersion: "",
	}
}

// validAlgorithm returns a FakeAlgorithm whose Validate() returns nil and
// whose identity matches validAlgorithmEntry. Tests override ValidateErr or
// mutate EntryValue to exercise failure branches.
func validAlgorithm() *ports.FakeAlgorithm {
	a := ports.NewFakeAlgorithm("embedding-cosine", "v0.4.0")
	a.OutputModeValue = ports.AlgorithmOutputModeObject
	a.EntryValue = validAlgorithmEntry()
	return a
}

// TestNew_SatisfiesPort verifies New returns a *Registry that satisfies the
// ports.AlgorithmRegistry interface at runtime (A1). The package-level
// compile-time assertion above already fails the build on drift; this test
// additionally documents the contract at the test layer and exercises the
// constructor.
func TestNew_SatisfiesPort(t *testing.T) {
	var ar ports.AlgorithmRegistry = algoregistry.New()
	if ar == nil {
		t.Fatal("algoregistry.New() returned nil; cannot satisfy ports.AlgorithmRegistry")
	}
}

// TestRegistry_Register exercises every Register branch in registry.go:
//   - happy path (A2): Validate passes, store records, Resolve returns same.
//   - raw validation failure (A3): non-sentinel ValidateErr propagates raw and
//     the identity is NOT subsequently resolvable.
//   - sentinel-chain ErrAlgoNotFound (A4): %v wrap, errors.Is(...) == false.
//   - sentinel-chain ErrAlgoAlreadyRegistered (A4): %v wrap, errors.Is(...) == false.
//   - wrapped-via-%w sentinel chain-walk (A4): inner fmt.Errorf("%w", sentinel)
//     still triggers the structural wrap because errors.Is walks the chain.
//   - collision (A5): second Register of the same (name, semver) returns
//     ErrAlgoAlreadyRegistered; original remains resolvable.
func TestRegistry_Register(t *testing.T) {
	ctx := context.Background()

	t.Run("success_stores_algorithm_and_resolves", func(t *testing.T) {
		reg := algoregistry.New()
		algo := validAlgorithm()
		if err := reg.Register(ctx, algo); err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		got, err := reg.Resolve(ctx, "embedding-cosine", "v0.4.0")
		if err != nil {
			t.Fatalf("post-register Resolve: unexpected error: %v", err)
		}
		if got == nil {
			t.Fatal("post-register Resolve returned nil")
		}
		if got.Name() != algo.Name() || got.Semver() != algo.Semver() {
			t.Errorf("got (%s, %s), want (%s, %s)", got.Name(), got.Semver(), algo.Name(), algo.Semver())
		}
	})

	t.Run("raw_non_sentinel_validation_error_propagates_verbatim", func(t *testing.T) {
		// CE-F4 + drop_008 storage_fake.go precedent: non-sentinel validation
		// failures return raw without wrap. Asserts the exact instance comes
		// back AND that the identity is NOT resolvable afterwards (A3).
		reg := algoregistry.New()
		raw := errors.New("custom non-sentinel validation failure")
		algo := validAlgorithm()
		algo.ValidateErr = raw

		err := reg.Register(ctx, algo)
		if err == nil {
			t.Fatal("expected error, got nil")
		}
		if !errors.Is(err, raw) {
			t.Errorf("err = %v; want errors.Is(err, raw) == true (CE-F4 raw propagation)", err)
		}
		// The structural wrap substrings MUST NOT appear — this is the raw
		// branch, not the sentinel-wrap branch.
		if strings.Contains(err.Error(), "algorithm: Register:") {
			t.Errorf("err = %q contains structural-wrap prefix; raw branch must not wrap", err.Error())
		}
		// Identity must NOT be resolvable — Register stored nothing on the
		// validation-failure branch.
		got, resolveErr := reg.Resolve(ctx, "embedding-cosine", "v0.4.0")
		if !errors.Is(resolveErr, ports.ErrAlgoNotFound) {
			t.Errorf("post-failed-register Resolve: err = %v; want ErrAlgoNotFound", resolveErr)
		}
		if got != nil {
			t.Errorf("post-failed-register Resolve returned non-nil: %+v", got)
		}
	})

	t.Run("sentinel_chain_ErrAlgoNotFound_wrapped_with_pct_v", func(t *testing.T) {
		// CE-C2 PATH X + CE-R6.4 (ErrAlgoNotFound branch): concrete
		// Validate() returning a sentinel triggers Register's structural
		// wrap via %v. errors.Is on the returned error must NOT match the
		// sentinel (the %v wrap defeats unwrap).
		reg := algoregistry.New()
		algo := validAlgorithm()
		algo.ValidateErr = ports.ErrAlgoNotFound

		err := reg.Register(ctx, algo)
		if err == nil {
			t.Fatal("expected structural error, got nil")
		}
		if errors.Is(err, ports.ErrAlgoNotFound) {
			t.Errorf("errors.Is(err, ErrAlgoNotFound) = true; want false (%%v wrap must defeat unwrap)")
		}
		for _, sub := range []string{
			"algorithm: Register:",
			"embedding-cosine@v0.4.0",
			"concrete Algorithm.Validate returned an error in the registry-owned-sentinel chain",
			"forbidden per SPEC §2.11",
			"algorithm not found", // original ErrAlgoNotFound message embedded via %v
		} {
			if !strings.Contains(err.Error(), sub) {
				t.Errorf("err.Error() = %q does not contain %q", err.Error(), sub)
			}
		}
	})

	t.Run("sentinel_chain_ErrAlgoAlreadyRegistered_wrapped_with_pct_v", func(t *testing.T) {
		// CE-C2 PATH X + CE-R6.4 (ErrAlgoAlreadyRegistered branch): symmetric
		// coverage of the second OR branch in Register's errors.Is(...) ||
		// errors.Is(...) check.
		reg := algoregistry.New()
		algo := validAlgorithm()
		algo.ValidateErr = ports.ErrAlgoAlreadyRegistered

		err := reg.Register(ctx, algo)
		if err == nil {
			t.Fatal("expected structural error, got nil")
		}
		if errors.Is(err, ports.ErrAlgoAlreadyRegistered) {
			t.Errorf("errors.Is(err, ErrAlgoAlreadyRegistered) = true; want false (%%v wrap must defeat unwrap)")
		}
		for _, sub := range []string{
			"algorithm: Register:",
			"embedding-cosine@v0.4.0",
			"concrete Algorithm.Validate returned an error in the registry-owned-sentinel chain",
			"forbidden per SPEC §2.11",
			"algorithm already registered", // original sentinel message embedded via %v
		} {
			if !strings.Contains(err.Error(), sub) {
				t.Errorf("err.Error() = %q does not contain %q", err.Error(), sub)
			}
		}
	})

	t.Run("wrapped_sentinel_chain_walk_via_pct_w", func(t *testing.T) {
		// CE-R6.3 chain-walk lock: a concrete Validate that WRAPS the
		// sentinel via fmt.Errorf("%w") must still trigger the structural
		// wrap because errors.Is walks the entire unwrap chain. A future
		// refactor to pointer-equality on the sentinel check would NOT catch
		// this and would break the contract; this test prevents that
		// regression.
		reg := algoregistry.New()
		algo := validAlgorithm()
		algo.ValidateErr = fmt.Errorf("custom wrap: %w", ports.ErrAlgoAlreadyRegistered)

		err := reg.Register(ctx, algo)
		if err == nil {
			t.Fatal("expected structural error, got nil")
		}
		// Per CE-R6.4 the structural wrap uses %v not %w — chain-walk back
		// to the sentinel must fail.
		if errors.Is(err, ports.ErrAlgoAlreadyRegistered) {
			t.Errorf("errors.Is(err, ErrAlgoAlreadyRegistered) = true; want false")
		}
		for _, sub := range []string{
			"algorithm: Register:",
			"embedding-cosine@v0.4.0",
			"concrete Algorithm.Validate returned an error in the registry-owned-sentinel chain",
			"forbidden per SPEC §2.11",
			"custom wrap", // outer envelope text preserved through %v formatting
		} {
			if !strings.Contains(err.Error(), sub) {
				t.Errorf("err.Error() = %q does not contain %q", err.Error(), sub)
			}
		}
	})

	t.Run("collision_returns_ErrAlgoAlreadyRegistered_and_original_remains_resolvable", func(t *testing.T) {
		reg := algoregistry.New()
		first := validAlgorithm()
		if err := reg.Register(ctx, first); err != nil {
			t.Fatalf("first Register: unexpected error: %v", err)
		}
		second := validAlgorithm()
		err := reg.Register(ctx, second)
		if !errors.Is(err, ports.ErrAlgoAlreadyRegistered) {
			t.Fatalf("got err %v, want errors.Is(err, ErrAlgoAlreadyRegistered) == true", err)
		}
		// Original algorithm remains resolvable — collision MUST NOT clobber
		// the previously stored entry.
		got, resolveErr := reg.Resolve(ctx, "embedding-cosine", "v0.4.0")
		if resolveErr != nil {
			t.Fatalf("Resolve after collision: unexpected error: %v", resolveErr)
		}
		if got == nil {
			t.Fatal("Resolve after collision returned nil; original entry was clobbered")
		}
		if got.Name() != first.Name() || got.Semver() != first.Semver() {
			t.Errorf("got (%s, %s), want (%s, %s)", got.Name(), got.Semver(), first.Name(), first.Semver())
		}
	})
}

// TestRegistry_Resolve verifies the two Resolve branches in registry.go:
//   - hit: returns the registered Algorithm with nil error.
//   - miss: returns (nil, ErrAlgoNotFound) per the SPEC §2.11 fail-loud
//     invariant (Resolve MUST NEVER return (nil, nil)).
func TestRegistry_Resolve(t *testing.T) {
	ctx := context.Background()

	t.Run("hit_returns_registered_algorithm", func(t *testing.T) {
		reg := algoregistry.New()
		algo := validAlgorithm()
		if err := reg.Register(ctx, algo); err != nil {
			t.Fatalf("Register: unexpected error: %v", err)
		}
		got, err := reg.Resolve(ctx, "embedding-cosine", "v0.4.0")
		if err != nil {
			t.Fatalf("Resolve hit: unexpected error: %v", err)
		}
		if got == nil {
			t.Fatal("Resolve hit returned nil")
		}
		if got.Name() != algo.Name() || got.Semver() != algo.Semver() {
			t.Errorf("got (%s, %s), want (%s, %s)", got.Name(), got.Semver(), algo.Name(), algo.Semver())
		}
	})

	t.Run("miss_returns_nil_and_ErrAlgoNotFound", func(t *testing.T) {
		reg := algoregistry.New()
		got, err := reg.Resolve(ctx, "never-registered", "v0.0.0")
		if !errors.Is(err, ports.ErrAlgoNotFound) {
			t.Fatalf("got err %v, want errors.Is(err, ErrAlgoNotFound) == true", err)
		}
		if got != nil {
			t.Errorf("got non-nil Algorithm on miss: %+v", got)
		}
	})
}

// TestRegistry_ConcurrentSafety exercises the SPEC §1.1.17
// concurrent-by-construction invariant by spawning numGoroutines goroutines,
// each performing numIterations alternating Register + Resolve calls under
// unique (name, semver) identities. The mage check / checkPkg gate enables
// the race detector by default per project norms; combined with this harness
// the mu.Lock discipline in Register / Resolve is exercised under contention.
// Counts are modest enough to keep the package gate fast.
func TestRegistry_ConcurrentSafety(t *testing.T) {
	const (
		numGoroutines = 10
		numIterations = 100
	)
	ctx := context.Background()
	reg := algoregistry.New()

	var wg sync.WaitGroup
	wg.Add(numGoroutines)
	for g := 0; g < numGoroutines; g++ {
		gid := g
		go func() {
			defer wg.Done()
			for i := 0; i < numIterations; i++ {
				name := fmt.Sprintf("algo-%d-%d", gid, i)
				algo := ports.NewFakeAlgorithm(name, "v1.0.0")
				if err := reg.Register(ctx, algo); err != nil {
					t.Errorf("Register(%s): unexpected error: %v", name, err)
					return
				}
				got, err := reg.Resolve(ctx, name, "v1.0.0")
				if err != nil {
					t.Errorf("Resolve(%s): unexpected error: %v", name, err)
					return
				}
				if got == nil || got.Name() != name {
					t.Errorf("Resolve(%s): got %+v, want non-nil with matching name", name, got)
					return
				}
			}
		}()
	}
	wg.Wait()

	// Sanity: a previously unregistered identity still misses with the
	// fail-loud sentinel even after the burst of concurrent activity.
	if _, err := reg.Resolve(ctx, "never-registered", "v9.9.9"); !errors.Is(err, ports.ErrAlgoNotFound) {
		t.Errorf("post-burst miss: err = %v; want ErrAlgoNotFound", err)
	}
}
