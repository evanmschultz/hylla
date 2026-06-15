package ports_test

import (
	"context"
	"errors"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/ports"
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

// TestAlgorithmRegistry_InterfaceAssertion guards against future drift in the
// Algorithm interface method set by constructing the fake and assigning it to
// an interface-typed variable.
func TestAlgorithmRegistry_InterfaceAssertion(t *testing.T) {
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
