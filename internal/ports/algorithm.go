// Package ports declares the rebuild's language-agnostic port interfaces and
// their corresponding DTO types. See types.go for the package-level doc comment.
//
// This file declares the AlgorithmRegistry port interface, the sibling
// Algorithm contract interface, and all algorithm-specific DTO types per SPEC
// §2.11 "Rebuild Algorithm Registry specification". The AlgorithmRegistry is
// the hexagonal boundary between Hylla's service layer and any concrete
// algorithm registry implementation; the first concrete in-memory adapter
// lands at internal/adapters/algoregistry/ in a future drop (post-DROP_10).
// No concrete adapter code is declared here. The FakeAlgorithmRegistry test
// double lands in a sibling file under internal/ports/ in DROP_10's later
// droplets.
package ports

import (
	"context"
	"errors"
	"fmt"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// ErrAlgoNotFound is returned by AlgorithmRegistry.Resolve on (name, semver)
// miss. Per SPEC §2.11 fail-loud invariants, Resolve callers receive this
// sentinel rather than (nil, nil) on a lookup miss — nil-without-error on a
// lookup miss is explicitly forbidden.
//
// ErrAlgoAlreadyRegistered is returned by AlgorithmRegistry.Register on
// (name, semver) identity collision against a previously registered
// Algorithm. Re-registering an identical (name, semver) pair is a fail-loud
// caller error per SPEC §2.11.
//
// Use errors.Is to check for these sentinels.
//
// These sentinels are registry-owned. Concrete Algorithm.Validate()
// implementations MUST NOT return them — returning a registry-owned sentinel
// from a per-algorithm Validate conflates validation with collision/miss.
// The prohibition extends to WRAPPING. Concrete Algorithm.Validate() MUST
// NOT surface ErrAlgoNotFound or ErrAlgoAlreadyRegistered ANYWHERE in the
// returned error's unwrap chain. Register checks via errors.Is, which walks
// the entire chain — wrapped sentinels are caught. AlgorithmRegistry.Register
// enforces this STRUCTURALLY at runtime: if algo.Validate() returns an error
// matching errors.Is(err, ErrAlgoNotFound) or
// errors.Is(err, ErrAlgoAlreadyRegistered) (chain-walk inclusive), Register
// WRAPS the error into the structural failure
// "algorithm: Register: <name>@<semver>: concrete Algorithm.Validate returned
// an error in the registry-owned-sentinel chain (forbidden per SPEC §2.11):
// <validateErr>" naming the algorithm + citing SPEC §2.11, rather than
// propagating the sentinel raw. The structural wrap uses %v (NOT %w) so
// callers cannot unwrap back to the original sentinel.
var (
	// ErrAlgoNotFound — Resolve miss sentinel per SPEC §2.11.
	ErrAlgoNotFound = errors.New("algorithm not found")

	// ErrAlgoAlreadyRegistered — Register (name, semver) collision sentinel
	// per SPEC §2.11.
	ErrAlgoAlreadyRegistered = errors.New("algorithm already registered")
)

// AlgorithmOutputMode is the enum naming the LLM-dispatch mechanism per SPEC
// §4.3.3:708. The constant set covers the three LLM modes (object, tool,
// auto) plus the explicit non-LLM marker AlgorithmOutputModeNA.
//
// Per CE-C1, the non-LLM constant value is the literal string "N/A" —
// matching SPEC §4.3.3:708's output_mode=N/A text verbatim. NOT "na" or
// "none" or any other alias.
//
// Authoritative source: SPEC §2.11, §4.3.3:708.
type AlgorithmOutputMode string

const (
	// AlgorithmOutputModeObject names the structured-object LLM dispatch
	// mode per SPEC §4.3.3:708.
	AlgorithmOutputModeObject AlgorithmOutputMode = "object"

	// AlgorithmOutputModeTool names the function/tool-invocation LLM
	// dispatch mode per SPEC §4.3.3:708.
	AlgorithmOutputModeTool AlgorithmOutputMode = "tool"

	// AlgorithmOutputModeAuto names the LLM-chosen-at-runtime dispatch
	// mode per SPEC §4.3.3:708.
	AlgorithmOutputModeAuto AlgorithmOutputMode = "auto"

	// AlgorithmOutputModeNA is the explicit non-LLM-algorithm marker. The
	// literal string "N/A" matches SPEC §4.3.3:708 output_mode=N/A
	// verbatim per CE-C1.
	AlgorithmOutputModeNA AlgorithmOutputMode = "N/A"
)

// AlgorithmEntry is the 8-field canonical metadata row for a registered
// Algorithm per SPEC §4.3.3:706-720. The AlgorithmRegistry stores executable
// Algorithm values, not flat AlgorithmEntry rows; Algorithm.Entry() is the
// projection used for §3.1.3 trust filtering, deprecation queries, and
// §4.3.3 metadata surfacing.
//
// Authoritative source: SPEC §2.11. Supporting refs: §4.3.3:695 (algo_metadata
// vocabulary), §4.3.3:708 (output_mode), §4.3.3:709 (model_keypath),
// §4.3.3:715 (deprecated_at + replacement_version), §4.3.3:720 (replayable
// silent omission prohibited).
type AlgorithmEntry struct {
	// Name is the algorithm identity. Mirrors Algorithm.Name(); pairs with
	// Semver to form the registry's (name, semver) lookup key. Validate()
	// rejects empty. Per SPEC §4.3.3.
	Name string

	// Semver is the algorithm version. Bumps create NEW registry entries
	// per §4.3.3 version-lifecycle invariant (existing entries are
	// immutable). Validate() rejects empty. Per SPEC §4.3.3.
	Semver string

	// OutputMode declares the structured-output mechanism per SPEC
	// §4.3.3:708. Non-LLM algorithms set this to AlgorithmOutputModeNA.
	// Validate() rejects values outside the known constant set.
	OutputMode AlgorithmOutputMode

	// ModelKeypath is the cascade keypath naming the model identifier for
	// this algorithm per SPEC §4.3.3:709. Required when OutputMode is an
	// LLM mode (object / tool / auto); MAY be empty when OutputMode is
	// AlgorithmOutputModeNA. Validate() enforces this LLM-conditional rule
	// per CE-FF2 PATH A.
	ModelKeypath string

	// Replayable is the explicit replay-status declaration per SPEC
	// §4.3.3:720 (silent omission is prohibited). Pointer-to-bool encodes
	// "explicitly declared" (non-nil) vs "caller forgot" (nil).
	// Validate() rejects nil per fail-loud-always.
	Replayable *bool

	// AlgoMetadata carries algorithm-defined structured params per SPEC
	// §4.3.3:695 (the unified algo_metadata vocabulary; distinct from the
	// open metadata key/value bag).
	AlgoMetadata map[string]any

	// DeprecatedAt is the optional deprecation timestamp per SPEC
	// §4.3.3:715. Nil = active entry; non-nil = deprecated (no longer
	// used for NEW edges; existing edges remain queryable).
	DeprecatedAt *time.Time

	// ReplacementVersion is the optional successor identifier per SPEC
	// §4.3.3:715. Empty when no replacement is named; non-empty alongside
	// a non-nil DeprecatedAt to point callers at the recommended
	// successor.
	ReplacementVersion string
}

// Validate checks the AlgorithmEntry invariants that AlgorithmRegistry.Register
// implementations MUST enforce before storing an algorithm. Concrete
// Algorithm.Validate() implementations typically delegate to this method on
// their derived Entry() value.
//
// Rules per SPEC §2.11 fail-loud invariants (five conditions, CE-FF2 PATH A
// + CE-C4):
//   - Name must be non-empty.
//   - Semver must be non-empty.
//   - OutputMode must be one of the four known constants
//     (AlgorithmOutputModeObject / AlgorithmOutputModeTool /
//     AlgorithmOutputModeAuto / AlgorithmOutputModeNA).
//   - Replayable must be non-nil (explicit declaration per §4.3.3:720; nil
//     is "caller forgot" — fail-loud).
//   - ModelKeypath must be non-empty when OutputMode is an LLM mode
//     (object / tool / auto). When OutputMode is AlgorithmOutputModeNA,
//     ModelKeypath MAY be empty. The runtime error string carries no
//     inline SPEC anchor per CE-C4 — the SPEC anchor lives in this godoc
//     and in the SPEC §2.11 body.
//
// Validation failure is an explicit error — never silently coerce.
//
// Authoritative source: SPEC §2.11 "Fail-loud invariants" section.
func (e *AlgorithmEntry) Validate() error {
	if e.Name == "" {
		return fmt.Errorf("algorithm: AlgorithmEntry.Validate: Name must be non-empty")
	}
	if e.Semver == "" {
		return fmt.Errorf("algorithm: AlgorithmEntry.Validate: Semver must be non-empty")
	}
	switch e.OutputMode {
	case AlgorithmOutputModeObject,
		AlgorithmOutputModeTool,
		AlgorithmOutputModeAuto,
		AlgorithmOutputModeNA:
		// recognized
	default:
		return fmt.Errorf(
			"algorithm: AlgorithmEntry.Validate: OutputMode %q must be one of {object, tool, auto, N/A}",
			e.OutputMode,
		)
	}
	if e.Replayable == nil {
		return fmt.Errorf("algorithm: AlgorithmEntry.Validate: Replayable must be explicitly declared (non-nil)")
	}
	switch e.OutputMode {
	case AlgorithmOutputModeObject, AlgorithmOutputModeTool, AlgorithmOutputModeAuto:
		if e.ModelKeypath == "" {
			return fmt.Errorf(
				"algorithm: AlgorithmEntry.Validate: ModelKeypath must be non-empty when OutputMode is LLM mode (%s)",
				e.OutputMode,
			)
		}
	}
	return nil
}

// AlgorithmInput is the input payload passed to Algorithm.Run. Callers
// pre-resolve the target NodeSet to a flat []string per CE-F6
// (future-narrowable to a typed core.NodeID alias when a future drop expands
// internal/core/; the alias migration is non-breaking per §3.1.2
// forward-compatibility discipline).
//
// Authoritative source: SPEC §2.11. Supporting refs: §3.1.1 (ArtifactRef),
// §4.3.3:695 (algo_metadata vocabulary).
type AlgorithmInput struct {
	// ArtifactRef scopes the algorithm to a specific artifact and branch
	// per SPEC §3.1.1.
	ArtifactRef core.ArtifactRef

	// NodeSet is the pre-resolved set of node IDs the algorithm should
	// operate over. []string per CE-F6 (future-narrowable to a typed
	// core.NodeID alias).
	NodeSet []string

	// AlgoMetadata carries algorithm-defined input params per SPEC
	// §4.3.3:695. The algorithm reads its own keys; unknown keys are NOT
	// silently ignored (algorithms validate their expected key set on
	// entry per fail-loud-always).
	AlgoMetadata map[string]any
}

// AlgorithmOutput is the return payload from Algorithm.Run. The output
// AlgoMetadata field shares its name with AlgorithmInput.AlgoMetadata so
// callers can persist and replay symmetrically: input metadata + run =
// same output metadata + result, modulo non-replayable algorithms which
// declare Replayable=false.
//
// Authoritative source: SPEC §2.11. Supporting ref: §4.3.3:695
// (algo_metadata vocabulary).
type AlgorithmOutput struct {
	// AlgoMetadata is the algorithm-defined output params per SPEC
	// §4.3.3:695. Same field name as AlgorithmInput.AlgoMetadata for
	// symmetric replay.
	AlgoMetadata map[string]any

	// Result is the algorithm-defined result payload. Type-erased at the
	// port boundary; concrete callers cast based on the resolved
	// algorithm's contract.
	Result any
}

// Algorithm is the 6-method contract each registered algorithm satisfies. It
// is self-describing: callers obtain identity, execution mode, the canonical
// AlgorithmEntry metadata row, structural self-validation, and runnable
// behavior from this single interface.
//
// AlgorithmRegistry.Register stores executable Algorithm values (not flat
// AlgorithmEntry rows); Entry() is the projection used for §3.1.3 trust
// filtering, deprecation queries, and §4.3.3 metadata surfacing.
//
// Authoritative source: SPEC §2.11. Supporting refs: §1.1.5 (hexagonal),
// §1.1.17 (concurrent + context cancellation), §3.1.3 (per-spawn config +
// trust filtering), §4.3.3 (algorithm registry storage shape).
type Algorithm interface {
	// Name returns the algorithm identity. Pairs with Semver to form the
	// registry's (name, semver) lookup key per SPEC §2.11.
	Name() string

	// Semver returns the algorithm version. Bumps create NEW registry
	// entries per §4.3.3 version-lifecycle invariant (existing entries
	// are immutable).
	Semver() string

	// OutputMode returns the structured-output mechanism per SPEC
	// §4.3.3:708. Non-LLM algorithms return AlgorithmOutputModeNA.
	OutputMode() AlgorithmOutputMode

	// Entry returns the canonical 8-field AlgorithmEntry metadata row for
	// this algorithm. The registry uses Entry() for §3.1.3 trust
	// filtering, deprecation queries, and §4.3.3 metadata surfacing.
	Entry() AlgorithmEntry

	// Validate is the structural self-validation invoked by
	// AlgorithmRegistry.Register BEFORE storage. Concrete implementations
	// MUST enforce at least the five AlgorithmEntry.Validate conditions
	// (Name non-empty, Semver non-empty, OutputMode known, Replayable
	// non-nil, ModelKeypath non-empty under LLM modes) per SPEC §2.11.
	//
	// Return-error contract (CE-F4 + drop_008 storage_fake.go precedent):
	// the returned error is propagated raw through AlgorithmRegistry.Register
	// (no wrap) for non-sentinel errors. Register does NOT decorate
	// non-sentinel validation failures.
	//
	// Sentinel-ownership contract (CE-FF1 + CE-C2 PATH X + CE-R6.3 — exact
	// wording load-bearing per A15): Concrete Algorithm.Validate()
	// implementations MUST NOT return ErrAlgoNotFound or
	// ErrAlgoAlreadyRegistered. The prohibition extends to WRAPPING.
	// Concrete Algorithm.Validate() MUST NOT surface ErrAlgoNotFound or
	// ErrAlgoAlreadyRegistered ANYWHERE in the returned error's unwrap
	// chain. Register checks via errors.Is, which walks the entire
	// chain — wrapped sentinels are caught. AlgorithmRegistry.Register
	// enforces this rule STRUCTURALLY: on a sentinel-bearing chain,
	// Register wraps the violation into
	// "algorithm: Register: <name>@<semver>: concrete Algorithm.Validate
	// returned an error in the registry-owned-sentinel chain (forbidden
	// per SPEC §2.11): <validateErr>" (using %v not %w, so errors.Is on
	// the structural error does NOT unwrap to the original sentinel).
	Validate() error

	// Run executes the algorithm against the input node set, returning the
	// result and the algorithm-defined metadata for replay.
	// Context-cancellable per SPEC §1.1.17.
	Run(ctx context.Context, in AlgorithmInput) (AlgorithmOutput, error)
}

// AlgorithmRegistry is the 2-method hexagonal boundary between Hylla's
// service layer and any concrete algorithm registry implementation per SPEC
// §2.11. The first concrete in-memory adapter lands at
// internal/adapters/algoregistry/ in a future drop (post-DROP_10); DROP_10
// ships this interface, the sibling Algorithm contract, DTO types, sentinel
// errors, and the FakeAlgorithmRegistry test double only.
//
// Minimum-viable surface per SPEC §2.11. Register validates the algorithm
// via algo.Validate() before storing. On validation failure, Register first
// checks whether the returned error's unwrap chain contains a registry-owned
// sentinel via errors.Is(err, ErrAlgoNotFound) or
// errors.Is(err, ErrAlgoAlreadyRegistered). If so, Register WRAPS the
// violation into a structural error of the form
// "algorithm: Register: <name>@<semver>: concrete Algorithm.Validate returned
// an error in the registry-owned-sentinel chain (forbidden per SPEC §2.11):
// <validateErr>" (the wrap uses %v not %w so the sentinel is not
// chain-recoverable through the structural error). Otherwise, Register
// returns the raw validate error verbatim (no wrap — conforms to the
// drop_008 StoragePort precedent). On (name, semver) collision, Register
// returns ErrAlgoAlreadyRegistered. Resolve returns the executable Algorithm
// or ErrAlgoNotFound.
//
// Explicit non-method: NO List method. Enumeration of all registered
// algorithms is deferred until a concrete consumer needs it (CE-9 YAGNI
// deferral; matches §2.10's discipline of declining StorageConfig at the
// port level). The future surface (TUI / MCP introspection / health-check)
// that needs enumeration will add the method then, in a non-breaking way.
//
// All methods accept ctx context.Context as the first parameter per SPEC
// §1.1.17 (concurrent-by-construction).
//
// Authoritative source: SPEC §2.11 "Rebuild Algorithm Registry specification".
// Supporting refs: §1.1.4 (primitives-not-policy), §1.1.5 (hexagonal),
// §1.1.6 (auditability + replay), §1.1.17 (concurrency + context
// cancellation), §3.1.3 (per-spawn config + trust filtering), §4.3.3
// (algorithm registry storage shape).
type AlgorithmRegistry interface {
	// Register registers an executable Algorithm under its self-declared
	// (Name(), Semver()) identity per SPEC §2.11. The implementation MUST
	// call algo.Validate() BEFORE storing.
	//
	// On validation failure, Register performs a STRUCTURAL
	// sentinel-ownership check per CE-C2 PATH X with CE-R6.3 chain-walk
	// semantics: errors.Is(validateErr, ErrAlgoNotFound) or
	// errors.Is(validateErr, ErrAlgoAlreadyRegistered) walks the entire
	// unwrap chain, so wrapped sentinels are caught. If the chain bears a
	// registry-owned sentinel, Register WRAPS the violation into the
	// CE-R6.4 reformulated structural error
	// "algorithm: Register: <name>@<semver>: concrete Algorithm.Validate
	// returned an error in the registry-owned-sentinel chain (forbidden
	// per SPEC §2.11): <validateErr>" using %v (NOT %w) — callers cannot
	// unwrap back to the sentinel; they see the structural failure, never
	// the sentinel. Otherwise (non-sentinel validation error), Register
	// returns the raw validate error verbatim (no wrap) per CE-F4 +
	// drop_008 storage_fake.go precedent.
	//
	// On identity collision against a previously registered
	// (Name(), Semver()) pair, Register returns ErrAlgoAlreadyRegistered.
	Register(ctx context.Context, algo Algorithm) error

	// Resolve looks up an executable Algorithm by (name, semver) identity
	// per SPEC §2.11. Returns the registered Algorithm (which exposes
	// Entry() for metadata) on hit, or the ErrAlgoNotFound sentinel on
	// miss. MUST NEVER return (nil, nil).
	Resolve(ctx context.Context, name, semver string) (Algorithm, error)
}
