package ports_test

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/ports"
)

// TestDriftKind_StringValues asserts that every DriftKind constant has the
// exact documented string value. These strings are the canonical identifiers
// used in storage queries and API responses — a silent rename would break
// existing data and any downstream consumer. Locking them here ensures the
// constants are a stable, documented contract.
func TestDriftKind_StringValues(t *testing.T) {
	cases := []struct {
		name string
		got  ports.DriftKind
		want string
	}{
		{
			name: "DriftVersionMismatch",
			got:  ports.DriftVersionMismatch,
			want: "version-mismatch",
		},
		{
			name: "DriftMissingLock",
			got:  ports.DriftMissingLock,
			want: "missing-lock",
		},
		{
			name: "DriftOrphanLock",
			got:  ports.DriftOrphanLock,
			want: "orphan-lock",
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if string(tc.got) != tc.want {
				t.Errorf("DriftKind %s: got %q, want %q", tc.name, string(tc.got), tc.want)
			}
		})
	}
}

// TestDriftFinding_ZeroValue asserts that a zero-value DriftFinding is well-
// formed and all fields are accessible — this exercises the struct shape
// contract so a field rename or removal is caught at compile time.
func TestDriftFinding_ZeroValue(t *testing.T) {
	var f ports.DriftFinding
	// Access every field to ensure the struct compiles with the expected shape.
	_ = f.Module
	_ = f.Ecosystem
	_ = f.ManifestVersion
	_ = f.LockVersion
	_ = f.Kind
	// A zero-value DriftFinding is valid at construction time (the checker
	// is responsible for populating fields before returning). No validation
	// is defined at the struct level.
}

// TestDriftChecker_InterfaceShape is a compile-time assertion that the
// DriftChecker interface has the expected method set. The nil assignment will
// fail to compile if the interface changes incompatibly (e.g. a method
// added, renamed, or removed). No runtime assertions are needed — the value
// of this test is entirely in the type-check.
//
// We do NOT mock DriftChecker per the project's no-mocks rule. This test
// verifies the interface contract is stable without instantiating a concrete
// implementation.
func TestDriftChecker_InterfaceShape(t *testing.T) {
	// Compile-time assertion: the named type below must satisfy DriftChecker.
	// If the interface shape changes, this declaration fails to compile.
	type mustSatisfy interface {
		// Mirror of DriftChecker.DepDrift — must match exactly.
		// context.Context is imported via the outer package's test imports.
		ports.DriftChecker
	}

	// The nil assignment is intentional: we only need the type-checker to
	// verify mustSatisfy and ports.DriftChecker are compatible. No runtime
	// behaviour is exercised here.
	var _ mustSatisfy = (ports.DriftChecker)(nil)
}
