package ports_test

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Compile-time interface-satisfaction assertions. These declarations cause a
// compile error immediately if FakeAlgorithmRegistry or FakeAlgorithm drift
// from the AlgorithmRegistry / Algorithm interfaces — no test run needed to
// catch the mismatch.
var (
	_ ports.AlgorithmRegistry = (*ports.FakeAlgorithmRegistry)(nil)
	_ ports.Algorithm         = (*ports.FakeAlgorithm)(nil)
)

// boolPtr returns a *bool pointing at b. Used to populate
// AlgorithmEntry.Replayable, which is a pointer-to-bool so callers can
// distinguish "explicitly declared" (non-nil) from "caller forgot" (nil)
// per SPEC §4.3.3:720.
func boolPtr(b bool) *bool { return &b }

// timePtr returns a *time.Time pointing at t. Used to populate
// AlgorithmEntry.DeprecatedAt, which is a pointer-to-time so callers can
// distinguish "active" (nil) from "deprecated" (non-nil) per SPEC §4.3.3:715.
func timePtr(t time.Time) *time.Time { return &t }

// validAlgorithmEntry returns a well-formed 8-field AlgorithmEntry suitable
// for use as the baseline in matrix-driven validation tests. Callers mutate
// one field at a time to exercise each Validate failure branch. Defaults
// model an LLM-mode object algorithm with a configured model keypath so the
// CE-FF2 PATH A ModelKeypath-non-empty rule is satisfied out of the box.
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

// validAlgorithm returns a FakeAlgorithm configured so Validate() returns
// nil. Identity matches validAlgorithmEntry (embedding-cosine@v0.4.0); the
// EntryValue is replaced with validAlgorithmEntry to give Validate a
// well-formed entry. Tests that need a failing Validate() override
// ValidateErr or mutate EntryValue.
func validAlgorithm() *ports.FakeAlgorithm {
	a := ports.NewFakeAlgorithm("embedding-cosine", "v0.4.0")
	a.OutputModeValue = ports.AlgorithmOutputModeObject
	a.EntryValue = validAlgorithmEntry()
	return a
}

// TestFakeAlgorithmRegistry_Register verifies Register's happy-path call
// recording, the (name, semver) collision sentinel, and post-validation
// storage-error propagation. Exhaustive Validate-failure coverage lives in
// TestFakeAlgorithmRegistry_Register_ValidationMatrix.
func TestFakeAlgorithmRegistry_Register(t *testing.T) {
	ctx := context.Background()

	t.Run("success records call", func(t *testing.T) {
		reg := ports.NewFakeAlgorithmRegistry()
		var ar ports.AlgorithmRegistry = reg
		algo := validAlgorithm()
		if err := ar.Register(ctx, algo); err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(reg.RegisterCalls) != 1 {
			t.Fatalf("RegisterCalls: got %d, want 1", len(reg.RegisterCalls))
		}
		if reg.RegisterCalls[0].Algo.Name() != algo.Name() {
			t.Errorf("Algo.Name() = %q, want %q", reg.RegisterCalls[0].Algo.Name(), algo.Name())
		}
	})

	t.Run("collision returns ErrAlgoAlreadyRegistered", func(t *testing.T) {
		reg := ports.NewFakeAlgorithmRegistry()
		var ar ports.AlgorithmRegistry = reg
		first := validAlgorithm()
		if err := ar.Register(ctx, first); err != nil {
			t.Fatalf("first register: unexpected error: %v", err)
		}
		// Second registration of the same (name, semver) must fail with the
		// registry-owned ErrAlgoAlreadyRegistered sentinel.
		second := validAlgorithm()
		err := ar.Register(ctx, second)
		if !errors.Is(err, ports.ErrAlgoAlreadyRegistered) {
			t.Fatalf("got err %v, want errors.Is(err, ErrAlgoAlreadyRegistered) == true", err)
		}
		// The colliding call MUST NOT be recorded — the slice still has
		// exactly one entry from the first registration.
		if len(reg.RegisterCalls) != 1 {
			t.Errorf("RegisterCalls: got %d, want 1 (collision must not record)", len(reg.RegisterCalls))
		}
	})

	t.Run("injected storage error still records call", func(t *testing.T) {
		sentinel := errors.New("registry storage error")
		reg := ports.NewFakeAlgorithmRegistry()
		reg.RegisterErr = sentinel
		var ar ports.AlgorithmRegistry = reg
		algo := validAlgorithm()
		err := ar.Register(ctx, algo)
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
		// Validation + collision both passed — call IS recorded even though
		// the post-storage error fires.
		if len(reg.RegisterCalls) != 1 {
			t.Errorf("RegisterCalls: got %d, want 1 (validation passed; call should be recorded)", len(reg.RegisterCalls))
		}
	})
}

// TestFakeAlgorithmRegistry_Register_ValidationMatrix exhaustively covers
// the AlgorithmEntry.Validate() branch matrix AND the Algorithm.Validate()
// short-circuit + sentinel-ownership structural enforcement paths.
//
// Matrix shape (18 cases — within the CE-FF4 widened 12-18 band):
//
//	4 happy paths (OutputMode = object / tool / auto / N/A)        = 4 cases
//	4 field-required failures (Name / Semver / OutputMode / Repl.) = 4 cases
//	2 Replayable pointer variants (true / false)                   = 2 cases
//	1 injected non-sentinel ValidateErr (raw-return path)          = 1 case
//	1 deprecation lifecycle (DeprecatedAt + ReplacementVersion)    = 1 case
//	1 AlgoMetadata exercised                                       = 1 case
//	2 CE-FF2 PATH A LLM-conditional ModelKeypath enforcement       = 2 cases
//	2 CE-C2 PATH X sentinel-ownership structural lock              = 2 cases
//	1 CE-FF3 asymmetric-deprecation (no replacement)               = 1 case
//	                                                               ─────────
//	                                                                18 cases
//
// Each case constructs a fresh FakeAlgorithmRegistry so state never leaks.
// On wantErr=true the call must NOT be recorded; on wantErr=false the call
// MUST be recorded exactly once.
func TestFakeAlgorithmRegistry_Register_ValidationMatrix(t *testing.T) {
	t.Helper()
	ctx := context.Background()

	// Helper closures for cases that mutate the FakeAlgorithm beyond just
	// the EntryValue. Returning a *FakeAlgorithm lets the table point at a
	// builder rather than inlining 18 copies of the boilerplate.
	type buildFn func() *ports.FakeAlgorithm

	withEntry := func(mutate func(*ports.AlgorithmEntry)) buildFn {
		return func() *ports.FakeAlgorithm {
			a := validAlgorithm()
			e := a.EntryValue
			mutate(&e)
			a.EntryValue = e
			a.OutputModeValue = e.OutputMode
			a.NameValue = e.Name
			a.SemverValue = e.Semver
			return a
		}
	}

	cases := []struct {
		// name is the sub-test name.
		name string
		// build returns the FakeAlgorithm under test.
		build buildFn
		// wantErr signals the expected wantErr outcome.
		wantErr bool
		// errSubstrings, when non-empty, are substrings that MUST appear in
		// err.Error() — used by field-required + LLM-conditional + sentinel-
		// ownership cases.
		errSubstrings []string
		// sentinelMustNotMatch, when non-nil, asserts errors.Is(err, sentinel)
		// returns FALSE. Used by the CE-C2 PATH X structural-wrap cases to
		// lock that the %v wrap defeats unwrap.
		sentinelMustNotMatch error
		// rawErrInstance, when non-nil, asserts the returned err IS this
		// exact instance (errors.Is). Used by case 11 to lock CE-F4
		// raw-propagation.
		rawErrInstance error
	}{
		// ── 1-4 happy paths (OutputMode variants) ────────────────────────
		{
			name: "happy_path_object_mode",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.OutputMode = ports.AlgorithmOutputModeObject
				e.ModelKeypath = "models.embedder"
			}),
			wantErr: false,
		},
		{
			name: "happy_path_tool_mode",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.OutputMode = ports.AlgorithmOutputModeTool
				e.ModelKeypath = "models.tool_llm"
			}),
			wantErr: false,
		},
		{
			name: "happy_path_auto_mode",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.OutputMode = ports.AlgorithmOutputModeAuto
				e.ModelKeypath = "models.dispatcher"
			}),
			wantErr: false,
		},
		{
			// CE-C1: AlgorithmOutputModeNA is the literal "N/A".
			name: "happy_path_na_mode_empty_ModelKeypath",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.OutputMode = ports.AlgorithmOutputModeNA
				e.ModelKeypath = ""
			}),
			wantErr: false,
		},

		// ── 5-8 field-required failures ──────────────────────────────────
		{
			name: "empty_Name",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.Name = ""
			}),
			wantErr:       true,
			errSubstrings: []string{"Name"},
		},
		{
			name: "empty_Semver",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.Semver = ""
			}),
			wantErr:       true,
			errSubstrings: []string{"Semver"},
		},
		{
			name: "unknown_OutputMode",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.OutputMode = ports.AlgorithmOutputMode("bogus")
			}),
			wantErr:       true,
			errSubstrings: []string{"OutputMode"},
		},
		{
			name: "nil_Replayable_pointer",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.Replayable = nil
			}),
			wantErr:       true,
			errSubstrings: []string{"Replayable"},
		},

		// ── 9-10 Replayable pointer variants ─────────────────────────────
		{
			name: "replayable_true_pointer",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.Replayable = boolPtr(true)
			}),
			wantErr: false,
		},
		{
			name: "replayable_false_pointer",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.Replayable = boolPtr(false)
			}),
			wantErr: false,
		},

		// ── 11 injected non-sentinel ValidateErr (CE-F4 raw-return) ──────
		{
			name: "injected_ValidateErr_on_algorithm",
			build: func() *ports.FakeAlgorithm {
				a := validAlgorithm()
				// Non-registry custom error — must propagate raw per CE-F4.
				a.ValidateErr = errors.New("custom validation failure")
				return a
			},
			wantErr:        true,
			rawErrInstance: nil, // populated lazily below via the same instance check
		},

		// ── 12 deprecation lifecycle (active deprecation + replacement) ──
		{
			name: "deprecated_entry_still_registerable",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.DeprecatedAt = timePtr(time.Now())
				e.ReplacementVersion = "v0.5.0"
				e.Replayable = boolPtr(true)
			}),
			wantErr: false,
		},

		// ── 13 AlgoMetadata exercised ────────────────────────────────────
		{
			name: "with_AlgoMetadata_populated",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.AlgoMetadata = map[string]any{"threshold": 0.78}
			}),
			wantErr: false,
		},

		// ── 14-15 CE-FF2 PATH A LLM-conditional ModelKeypath enforcement ─
		{
			// LLM mode (object) with empty ModelKeypath — must reject.
			// Per CE-C4: do NOT assert "SPEC §4.3.3:709" in the runtime
			// error message — that anchor lives in godoc only.
			name: "llm_mode_empty_ModelKeypath_object",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.OutputMode = ports.AlgorithmOutputModeObject
				e.ModelKeypath = ""
			}),
			wantErr:       true,
			errSubstrings: []string{"ModelKeypath", "OutputMode is LLM mode"},
		},
		{
			// LLM mode (object) WITH ModelKeypath set — must pass.
			name: "llm_mode_set_ModelKeypath",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.OutputMode = ports.AlgorithmOutputModeObject
				e.ModelKeypath = "models.dm_llm"
			}),
			wantErr: false,
		},

		// ── 16 + 16b CE-C2 PATH X + CE-R6.1 + CE-R6.4 structural lock ────
		{
			// REGRESSION LOCK (CE-FF1 + CE-C2 PATH X + CE-R6.1
			// ErrAlgoAlreadyRegistered branch + CE-R6.4 chain-grammar):
			// concrete Algorithm.Validate() implementations MUST NOT return
			// registry-owned sentinels ANYWHERE in the unwrap chain.
			// Register enforces this STRUCTURALLY via errors.Is walking the
			// chain — wrapped sentinels are caught. The structural wrap
			// uses %v (NOT %w) so errors.Is on the wrapped error does NOT
			// match the original sentinel. Symmetric case 16b covers the
			// ErrAlgoNotFound branch. Documented in SPEC §2.11 Fail-loud
			// invariants.
			name: "algo_validate_returns_ErrAlgoAlreadyRegistered",
			build: func() *ports.FakeAlgorithm {
				a := validAlgorithm()
				a.ValidateErr = ports.ErrAlgoAlreadyRegistered
				return a
			},
			wantErr: true,
			errSubstrings: []string{
				"concrete Algorithm.Validate returned an error in the registry-owned-sentinel chain",
				"SPEC §2.11",
				"embedding-cosine@v0.4.0",
			},
			sentinelMustNotMatch: ports.ErrAlgoAlreadyRegistered,
		},
		{
			// REGRESSION LOCK (CE-R6.1 ErrAlgoNotFound branch of CE-C2
			// PATH X): symmetric coverage of the second OR branch in
			// Register's errors.Is(...) || errors.Is(...) check. Without
			// this case, the ErrAlgoNotFound branch is structurally dead —
			// case 16 only exercises ErrAlgoAlreadyRegistered.
			name: "algo_validate_returns_ErrAlgoNotFound",
			build: func() *ports.FakeAlgorithm {
				a := validAlgorithm()
				a.ValidateErr = ports.ErrAlgoNotFound
				return a
			},
			wantErr: true,
			errSubstrings: []string{
				"concrete Algorithm.Validate returned an error in the registry-owned-sentinel chain",
				"SPEC §2.11",
				"embedding-cosine@v0.4.0",
			},
			sentinelMustNotMatch: ports.ErrAlgoNotFound,
		},

		// ── 17 CE-FF3 asymmetric-deprecation (no replacement) ────────────
		{
			// Deprecated entry with no replacement is permitted — the SPEC
			// does NOT require a successor identifier. Locks the
			// asymmetric-deprecation contract per CE-FF3.
			name: "deprecated_no_replacement",
			build: withEntry(func(e *ports.AlgorithmEntry) {
				e.DeprecatedAt = timePtr(time.Now())
				e.ReplacementVersion = ""
				e.Replayable = boolPtr(true)
				e.OutputMode = ports.AlgorithmOutputModeObject
				e.ModelKeypath = "models.embedder"
			}),
			wantErr: false,
		},
	}

	for i := range cases {
		tc := cases[i]
		t.Run(tc.name, func(t *testing.T) {
			reg := ports.NewFakeAlgorithmRegistry()
			var ar ports.AlgorithmRegistry = reg
			algo := tc.build()

			// Capture the algorithm's configured ValidateErr BEFORE Register
			// runs so case 11's raw-instance assertion has the instance.
			// algo is *ports.FakeAlgorithm (concrete buildFn return type).
			configuredValidateErr := algo.ValidateErr

			err := ar.Register(ctx, algo)

			if tc.wantErr {
				if err == nil {
					t.Fatal("expected error, got nil")
				}
				if len(reg.RegisterCalls) != 0 {
					t.Errorf("RegisterCalls: got %d, want 0 (failure must not record)", len(reg.RegisterCalls))
				}
				for _, sub := range tc.errSubstrings {
					if !strings.Contains(err.Error(), sub) {
						t.Errorf("err.Error() = %q does not contain %q", err.Error(), sub)
					}
				}
				if tc.sentinelMustNotMatch != nil {
					if errors.Is(err, tc.sentinelMustNotMatch) {
						t.Errorf("errors.Is(err, %v) = true; want false (structural wrap with %%v must defeat unwrap)", tc.sentinelMustNotMatch)
					}
				}
				// Case 11 lock: returned error IS the raw instance (no
				// wrap) per CE-F4. The case's `rawErrInstance` field is
				// nil because Go literal-struct init can't reference the
				// builder's closure-local sentinel — we recover the
				// instance from the constructed FakeAlgorithm post-build.
				if tc.name == "injected_ValidateErr_on_algorithm" {
					if configuredValidateErr == nil {
						t.Fatal("test setup error: expected ValidateErr to be configured on FakeAlgorithm")
					}
					if !errors.Is(err, configuredValidateErr) {
						t.Errorf("err = %v; want errors.Is(err, configuredValidateErr) == true (raw propagation per CE-F4)", err)
					}
				}
			} else {
				if err != nil {
					t.Fatalf("unexpected error: %v", err)
				}
				if len(reg.RegisterCalls) != 1 {
					t.Fatalf("RegisterCalls: got %d, want 1", len(reg.RegisterCalls))
				}
			}
		})
	}
}

// TestFakeAlgorithmRegistry_Resolve verifies the happy-path and sentinel-miss
// behaviors of Resolve.
func TestFakeAlgorithmRegistry_Resolve(t *testing.T) {
	ctx := context.Background()

	t.Run("success returns configured result", func(t *testing.T) {
		reg := ports.NewFakeAlgorithmRegistry()
		want := validAlgorithm()
		reg.ResolveResult = want
		var ar ports.AlgorithmRegistry = reg
		got, err := ar.Resolve(ctx, "embedding-cosine", "v0.4.0")
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if got == nil {
			t.Fatal("got nil Algorithm, want non-nil")
		}
		if got.Name() != want.Name() || got.Semver() != want.Semver() {
			t.Errorf("got (%s, %s), want (%s, %s)", got.Name(), got.Semver(), want.Name(), want.Semver())
		}
		if len(reg.ResolveCalls) != 1 {
			t.Fatalf("ResolveCalls: got %d, want 1", len(reg.ResolveCalls))
		}
		if reg.ResolveCalls[0].Name != "embedding-cosine" || reg.ResolveCalls[0].Semver != "v0.4.0" {
			t.Errorf("ResolveCalls[0] = %+v, want {embedding-cosine, v0.4.0}", reg.ResolveCalls[0])
		}
	})

	t.Run("sentinel error path returns ErrAlgoNotFound", func(t *testing.T) {
		reg := ports.NewFakeAlgorithmRegistry()
		reg.ResolveErr = ports.ErrAlgoNotFound
		var ar ports.AlgorithmRegistry = reg
		got, err := ar.Resolve(ctx, "missing", "v0.0.0")
		if !errors.Is(err, ports.ErrAlgoNotFound) {
			t.Fatalf("got err %v, want errors.Is(err, ErrAlgoNotFound) == true", err)
		}
		if got != nil {
			t.Errorf("got non-nil Algorithm on ErrAlgoNotFound: %+v", got)
		}
		// Call is still recorded even on sentinel error.
		if len(reg.ResolveCalls) != 1 {
			t.Errorf("ResolveCalls: got %d, want 1", len(reg.ResolveCalls))
		}
	})

	t.Run("miss with no configured result returns ErrAlgoNotFound", func(t *testing.T) {
		// No Register, no ResolveResult, no ResolveErr — Resolve must still
		// return the ErrAlgoNotFound sentinel rather than (nil, nil) per the
		// SPEC §2.11 fail-loud invariant.
		reg := ports.NewFakeAlgorithmRegistry()
		var ar ports.AlgorithmRegistry = reg
		got, err := ar.Resolve(ctx, "never-registered", "v1.0.0")
		if !errors.Is(err, ports.ErrAlgoNotFound) {
			t.Fatalf("got err %v, want errors.Is(err, ErrAlgoNotFound) == true", err)
		}
		if got != nil {
			t.Errorf("got non-nil Algorithm on miss: %+v", got)
		}
	})

	t.Run("post-register resolve returns stored algorithm", func(t *testing.T) {
		reg := ports.NewFakeAlgorithmRegistry()
		var ar ports.AlgorithmRegistry = reg
		algo := validAlgorithm()
		if err := ar.Register(ctx, algo); err != nil {
			t.Fatalf("register: unexpected error: %v", err)
		}
		got, err := ar.Resolve(ctx, "embedding-cosine", "v0.4.0")
		if err != nil {
			t.Fatalf("resolve: unexpected error: %v", err)
		}
		if got == nil {
			t.Fatal("post-register Resolve returned nil; want stored algorithm")
		}
		if got.Name() != algo.Name() || got.Semver() != algo.Semver() {
			t.Errorf("got (%s, %s), want (%s, %s)", got.Name(), got.Semver(), algo.Name(), algo.Semver())
		}
	})
}

// TestAlgorithmRegistry_InterfaceAssertion guards against future drift in the
// AlgorithmRegistry method set by constructing the fake and assigning it to
// an interface-typed variable. The file-level `var _ AlgorithmRegistry =
// (*FakeAlgorithmRegistry)(nil)` assertion at the top of this file already
// fails the build on drift, but this runtime assignment additionally
// documents the contract at the test layer.
func TestAlgorithmRegistry_InterfaceAssertion(t *testing.T) {
	var ar ports.AlgorithmRegistry = ports.NewFakeAlgorithmRegistry()
	if ar == nil {
		t.Fatal("NewFakeAlgorithmRegistry returned nil; cannot satisfy AlgorithmRegistry")
	}
	var a ports.Algorithm = ports.NewFakeAlgorithm("embedding-cosine", "v0.4.0")
	if a == nil {
		t.Fatal("NewFakeAlgorithm returned nil; cannot satisfy Algorithm")
	}
}

// TestFakeAlgorithm_Validate verifies the CE-C5 precedence contract documented
// on the FakeAlgorithm struct in algorithm_fake.go: ValidateErr takes ABSOLUTE
// precedence over EntryValue.Validate(). Three sub-tests lock the three
// branches of the precedence rule.
func TestFakeAlgorithm_Validate(t *testing.T) {
	t.Run("delegates_to_EntryValue_Validate", func(t *testing.T) {
		// ValidateErr nil + invalid EntryValue (Name="") — Validate must
		// delegate to EntryValue.Validate() and surface its "Name" error.
		a := validAlgorithm()
		a.ValidateErr = nil
		a.EntryValue.Name = ""
		err := a.Validate()
		if err == nil {
			t.Fatal("expected error from EntryValue.Validate(), got nil")
		}
		if !strings.Contains(err.Error(), "Name") {
			t.Errorf("err.Error() = %q does not contain %q", err.Error(), "Name")
		}
	})

	t.Run("injected_ValidateErr_returned", func(t *testing.T) {
		// ValidateErr non-nil + EntryValue valid — Validate must return the
		// injected error directly (not the EntryValue.Validate result, which
		// would be nil here anyway).
		customErr := errors.New("custom validate failure")
		a := validAlgorithm()
		a.ValidateErr = customErr
		err := a.Validate()
		if !errors.Is(err, customErr) {
			t.Errorf("err = %v; want errors.Is(err, customErr) == true", err)
		}
	})

	t.Run("precedence_ValidateErr_over_invalid_Entry", func(t *testing.T) {
		// CE-C5 precedence lock: ValidateErr non-nil AND EntryValue invalid
		// (Name=""). Validate MUST return the injected customErr, NOT the
		// EntryValue.Validate "Name must be non-empty" error. Asserts (a) the
		// returned error matches customErr via errors.Is, and (b) the error
		// message does NOT contain "Name" (which would indicate the
		// EntryValue.Validate path ran).
		customErr := errors.New("custom precedence sentinel")
		a := validAlgorithm()
		a.ValidateErr = customErr
		a.EntryValue.Name = ""
		err := a.Validate()
		if !errors.Is(err, customErr) {
			t.Errorf("err = %v; want errors.Is(err, customErr) == true (ValidateErr precedence)", err)
		}
		if strings.Contains(err.Error(), "Name") {
			t.Errorf("err.Error() = %q contains %q — EntryValue.Validate path ran (CE-C5 precedence broken)", err.Error(), "Name")
		}
	})
}

// TestFakeAlgorithm_RunRecords verifies FakeAlgorithm.Run records the input
// under mu.Lock and returns the configured (RunResult, RunErr) pair verbatim.
func TestFakeAlgorithm_RunRecords(t *testing.T) {
	ctx := context.Background()

	t.Run("records_input_and_returns_configured_result", func(t *testing.T) {
		a := validAlgorithm()
		wantResult := ports.AlgorithmOutput{
			AlgoMetadata: map[string]any{"score": 0.93},
			Result:       "result-payload",
		}
		a.RunResult = wantResult
		input := ports.AlgorithmInput{
			NodeSet:      []string{"node-1", "node-2"},
			AlgoMetadata: map[string]any{"k": "v"},
		}
		got, err := a.Run(ctx, input)
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(a.RunCalls) != 1 {
			t.Fatalf("RunCalls: got %d, want 1", len(a.RunCalls))
		}
		if len(a.RunCalls[0].NodeSet) != 2 || a.RunCalls[0].NodeSet[0] != "node-1" {
			t.Errorf("RunCalls[0].NodeSet = %v, want [node-1 node-2]", a.RunCalls[0].NodeSet)
		}
		if got.Result != "result-payload" {
			t.Errorf("got.Result = %v, want %q", got.Result, "result-payload")
		}
	})

	t.Run("error_injection_returns_zero_output_and_err", func(t *testing.T) {
		a := validAlgorithm()
		injected := errors.New("run-side failure")
		a.RunErr = injected
		got, err := a.Run(ctx, ports.AlgorithmInput{})
		if !errors.Is(err, injected) {
			t.Errorf("err = %v; want errors.Is(err, injected) == true", err)
		}
		// Zero-value AlgorithmOutput: both fields nil/zero.
		if got.AlgoMetadata != nil {
			t.Errorf("got.AlgoMetadata = %v, want nil", got.AlgoMetadata)
		}
		if got.Result != nil {
			t.Errorf("got.Result = %v, want nil", got.Result)
		}
		// Call IS still recorded even on error path.
		if len(a.RunCalls) != 1 {
			t.Errorf("RunCalls: got %d, want 1 (record before error return)", len(a.RunCalls))
		}
	})
}

// TestFakeAlgorithm_SelfDescribe asserts the six Algorithm methods return the
// constructor-configured + field-configured values verbatim. Per CE-C1 the
// OutputMode default is AlgorithmOutputModeNA whose literal string value is
// "N/A".
func TestFakeAlgorithm_SelfDescribe(t *testing.T) {
	a := ports.NewFakeAlgorithm("embedding-cosine", "v0.4.0")
	if a.Name() != "embedding-cosine" {
		t.Errorf("Name() = %q, want %q", a.Name(), "embedding-cosine")
	}
	if a.Semver() != "v0.4.0" {
		t.Errorf("Semver() = %q, want %q", a.Semver(), "v0.4.0")
	}
	// CE-C1 literal verification: default OutputMode == AlgorithmOutputModeNA
	// AND its string value is "N/A" verbatim per SPEC §4.3.3:708.
	if a.OutputMode() != ports.AlgorithmOutputModeNA {
		t.Errorf("OutputMode() = %v, want AlgorithmOutputModeNA", a.OutputMode())
	}
	if string(a.OutputMode()) != "N/A" {
		t.Errorf("string(OutputMode()) = %q, want %q (CE-C1 literal)", string(a.OutputMode()), "N/A")
	}
	// Entry() returns the 8-field EntryValue verbatim (defaults populated by
	// NewFakeAlgorithm).
	got := a.Entry()
	if got.Name != "embedding-cosine" || got.Semver != "v0.4.0" {
		t.Errorf("Entry() identity = (%s, %s), want (embedding-cosine, v0.4.0)", got.Name, got.Semver)
	}
	if got.OutputMode != ports.AlgorithmOutputModeNA {
		t.Errorf("Entry().OutputMode = %v, want AlgorithmOutputModeNA", got.OutputMode)
	}
	if got.ModelKeypath != "" {
		t.Errorf("Entry().ModelKeypath = %q, want \"\" (NA mode default)", got.ModelKeypath)
	}
	if got.Replayable == nil || *got.Replayable != true {
		t.Errorf("Entry().Replayable = %v, want ptr-to-true", got.Replayable)
	}
	if got.AlgoMetadata != nil {
		t.Errorf("Entry().AlgoMetadata = %v, want nil", got.AlgoMetadata)
	}
	if got.DeprecatedAt != nil {
		t.Errorf("Entry().DeprecatedAt = %v, want nil", got.DeprecatedAt)
	}
	if got.ReplacementVersion != "" {
		t.Errorf("Entry().ReplacementVersion = %q, want \"\"", got.ReplacementVersion)
	}
}

// entryValidateCase is a single row in the AlgorithmEntry.Validate-standalone
// matrix. Each row mutates a baseline entry and asserts the expected
// validation outcome.
type entryValidateCase struct {
	name          string
	mutate        func(*ports.AlgorithmEntry)
	wantErr       bool
	errSubstrings []string
}

// entryValidateMatrixCases enumerates the AlgorithmEntry.Validate matrix
// subset (15 cases — cases 1-10, 12-15, 17 of droplet_10_2's Register matrix;
// excludes cases 11, 16, 16b which exercise FakeAlgorithm.ValidateErr at the
// Algorithm.Validate layer, not the AlgorithmEntry.Validate layer).
func entryValidateMatrixCases() []entryValidateCase {
	return []entryValidateCase{
		// ── 1-4 happy paths (OutputMode variants) ────────────────────────
		{
			name: "happy_path_object_mode",
			mutate: func(e *ports.AlgorithmEntry) {
				e.OutputMode = ports.AlgorithmOutputModeObject
				e.ModelKeypath = "models.embedder"
			},
		},
		{
			name: "happy_path_tool_mode",
			mutate: func(e *ports.AlgorithmEntry) {
				e.OutputMode = ports.AlgorithmOutputModeTool
				e.ModelKeypath = "models.tool_llm"
			},
		},
		{
			name: "happy_path_auto_mode",
			mutate: func(e *ports.AlgorithmEntry) {
				e.OutputMode = ports.AlgorithmOutputModeAuto
				e.ModelKeypath = "models.dispatcher"
			},
		},
		{
			name: "happy_path_na_mode_empty_ModelKeypath",
			mutate: func(e *ports.AlgorithmEntry) {
				e.OutputMode = ports.AlgorithmOutputModeNA
				e.ModelKeypath = ""
			},
		},

		// ── 5-8 field-required failures ──────────────────────────────────
		{
			name:          "empty_Name",
			mutate:        func(e *ports.AlgorithmEntry) { e.Name = "" },
			wantErr:       true,
			errSubstrings: []string{"Name"},
		},
		{
			name:          "empty_Semver",
			mutate:        func(e *ports.AlgorithmEntry) { e.Semver = "" },
			wantErr:       true,
			errSubstrings: []string{"Semver"},
		},
		{
			name:          "unknown_OutputMode",
			mutate:        func(e *ports.AlgorithmEntry) { e.OutputMode = ports.AlgorithmOutputMode("bogus") },
			wantErr:       true,
			errSubstrings: []string{"OutputMode"},
		},
		{
			name:          "nil_Replayable_pointer",
			mutate:        func(e *ports.AlgorithmEntry) { e.Replayable = nil },
			wantErr:       true,
			errSubstrings: []string{"Replayable"},
		},

		// ── 9-10 Replayable pointer variants ─────────────────────────────
		{
			name:   "replayable_true_pointer",
			mutate: func(e *ports.AlgorithmEntry) { e.Replayable = boolPtr(true) },
		},
		{
			name:   "replayable_false_pointer",
			mutate: func(e *ports.AlgorithmEntry) { e.Replayable = boolPtr(false) },
		},

		// ── 12 deprecation lifecycle (active deprecation + replacement) ──
		{
			name: "deprecated_entry_still_valid",
			mutate: func(e *ports.AlgorithmEntry) {
				e.DeprecatedAt = timePtr(time.Now())
				e.ReplacementVersion = "v0.5.0"
			},
		},

		// ── 13 AlgoMetadata exercised ────────────────────────────────────
		{
			name: "with_AlgoMetadata_populated",
			mutate: func(e *ports.AlgorithmEntry) {
				e.AlgoMetadata = map[string]any{"threshold": 0.78}
			},
		},

		// ── 14-15 CE-FF2 PATH A LLM-conditional ModelKeypath enforcement ─
		{
			name: "llm_mode_empty_ModelKeypath_object",
			mutate: func(e *ports.AlgorithmEntry) {
				e.OutputMode = ports.AlgorithmOutputModeObject
				e.ModelKeypath = ""
			},
			wantErr:       true,
			errSubstrings: []string{"ModelKeypath", "OutputMode is LLM mode"},
		},
		{
			name: "llm_mode_set_ModelKeypath",
			mutate: func(e *ports.AlgorithmEntry) {
				e.OutputMode = ports.AlgorithmOutputModeObject
				e.ModelKeypath = "models.dm_llm"
			},
		},

		// ── 17 CE-FF3 asymmetric-deprecation (no replacement) ────────────
		{
			name: "deprecated_no_replacement",
			mutate: func(e *ports.AlgorithmEntry) {
				e.DeprecatedAt = timePtr(time.Now())
				e.ReplacementVersion = ""
				e.OutputMode = ports.AlgorithmOutputModeObject
				e.ModelKeypath = "models.embedder"
			},
		},
	}
}

// TestAlgorithmEntry_Validate_Standalone exercises AlgorithmEntry.Validate()
// directly (without going through AlgorithmRegistry.Register). Mirror subset
// of droplet_10_2's Register matrix — excludes cases 11, 16, 16b which
// exercise FakeAlgorithm.ValidateErr at the Algorithm.Validate layer. Per
// CE-C4 the runtime error strings carry NO inline SPEC anchor (e.g. no
// "SPEC §4.3.3:709") — only the field-name substrings asserted here.
func TestAlgorithmEntry_Validate_Standalone(t *testing.T) {
	cases := entryValidateMatrixCases()
	for i := range cases {
		tc := cases[i]
		t.Run(tc.name, func(t *testing.T) {
			entry := validAlgorithmEntry()
			tc.mutate(&entry)
			err := entry.Validate()
			if tc.wantErr {
				if err == nil {
					t.Fatal("expected error, got nil")
				}
				for _, sub := range tc.errSubstrings {
					if !strings.Contains(err.Error(), sub) {
						t.Errorf("err.Error() = %q does not contain %q", err.Error(), sub)
					}
				}
			} else {
				if err != nil {
					t.Fatalf("unexpected error: %v", err)
				}
			}
		})
	}
}

// TestFakeAlgorithmRegistry_ConcurrentSafety verifies the registry's mu.Lock
// discipline by spawning 10 goroutines, each performing 100 alternating
// Register + Resolve calls with unique (name, semver) pairs. Combined with the
// `-race` flag (default on mage gates) this exercises the SPEC §1.1.17
// concurrent-by-construction invariant. Post-fence, RegisterCalls and
// ResolveCalls must each have exactly 10*100 = 1000 entries.
func TestFakeAlgorithmRegistry_ConcurrentSafety(t *testing.T) {
	const (
		numGoroutines = 10
		numIterations = 100
	)
	ctx := context.Background()
	reg := ports.NewFakeAlgorithmRegistry()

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
				if _, err := reg.Resolve(ctx, name, "v1.0.0"); err != nil {
					t.Errorf("Resolve(%s): unexpected error: %v", name, err)
					return
				}
			}
		}()
	}
	wg.Wait()

	wantRegister := numGoroutines * numIterations
	wantResolve := numGoroutines * numIterations
	if len(reg.RegisterCalls) != wantRegister {
		t.Errorf("RegisterCalls: got %d, want %d", len(reg.RegisterCalls), wantRegister)
	}
	if len(reg.ResolveCalls) != wantResolve {
		t.Errorf("ResolveCalls: got %d, want %d", len(reg.ResolveCalls), wantResolve)
	}
}

// TestFakeAlgorithmRegistry_Register_WrappedSentinelChainWalk (CE-Q1) locks
// the CE-R6.3 chain-walk semantic: a concrete Algorithm.Validate that WRAPS a
// registry-owned sentinel via fmt.Errorf("%w") must still trigger the
// structural wrap in Register (because errors.Is walks the entire unwrap
// chain). A future refactor to pointer-equality on the sentinel check would
// NOT catch this and would break the contract; this test prevents that
// regression.
func TestFakeAlgorithmRegistry_Register_WrappedSentinelChainWalk(t *testing.T) {
	ctx := context.Background()
	reg := ports.NewFakeAlgorithmRegistry()
	algo := validAlgorithm()
	// Wrap the registry-owned sentinel inside a non-sentinel envelope.
	// errors.Is(algo.Validate(), ErrAlgoAlreadyRegistered) returns TRUE
	// because %w preserves the unwrap chain.
	algo.ValidateErr = fmt.Errorf("custom wrap: %w", ports.ErrAlgoAlreadyRegistered)

	err := reg.Register(ctx, algo)
	if err == nil {
		t.Fatal("expected structural error, got nil")
	}
	// Per CE-R6.4 the structural wrap uses %v (NOT %w), so errors.Is on the
	// returned error must NOT match the original sentinel — the wrap defeats
	// chain-walk back to the sentinel.
	if errors.Is(err, ports.ErrAlgoAlreadyRegistered) {
		t.Errorf("errors.Is(err, ErrAlgoAlreadyRegistered) = true; want false (%%v wrap must defeat unwrap)")
	}
	// Structural error string must carry the documented substrings.
	wantSubstrings := []string{
		"algorithm: Register",
		"embedding-cosine@v0.4.0",
		"concrete Algorithm.Validate returned an error in the registry-owned-sentinel chain",
		"SPEC §2.11",
		"custom wrap",
	}
	for _, sub := range wantSubstrings {
		if !strings.Contains(err.Error(), sub) {
			t.Errorf("err.Error() = %q does not contain %q", err.Error(), sub)
		}
	}
	// Failure branch must NOT record the call.
	if len(reg.RegisterCalls) != 0 {
		t.Errorf("RegisterCalls: got %d, want 0 (sentinel-wrap failure must not record)", len(reg.RegisterCalls))
	}
}

// TestFakeAlgorithmRegistry_Resolve_ErrAndResultPaired (CE-Q2) locks the
// FakeAlgorithmRegistry godoc-documented precedence: when ResolveErr is set,
// ResolveErr is returned; when ResolveResult is ALSO set, the configured
// result is returned ALONGSIDE the error rather than nil. Exercises the
// algorithm_fake.go:182-184 branch that would otherwise be uncovered.
func TestFakeAlgorithmRegistry_Resolve_ErrAndResultPaired(t *testing.T) {
	ctx := context.Background()
	reg := ports.NewFakeAlgorithmRegistry()
	customErr := errors.New("custom resolve error")
	customResult := ports.NewFakeAlgorithm("x", "v1")
	reg.ResolveErr = customErr
	reg.ResolveResult = customResult

	got, err := reg.Resolve(ctx, "any", "any")
	if !errors.Is(err, customErr) {
		t.Errorf("err = %v; want errors.Is(err, customErr) == true", err)
	}
	if got == nil {
		t.Fatal("got nil Algorithm; want paired ResolveResult alongside ResolveErr")
	}
	// Interface equality: both reference the same underlying *FakeAlgorithm.
	if got != ports.Algorithm(customResult) {
		t.Errorf("got = %v, want customResult (paired result)", got)
	}
	if got.Name() != "x" || got.Semver() != "v1" {
		t.Errorf("got identity (%s, %s), want (x, v1)", got.Name(), got.Semver())
	}
}
