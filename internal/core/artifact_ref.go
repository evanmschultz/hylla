// Package core declares the rebuild's foundation value types — the smallest
// concrete shapes every other Hylla package composes through.
//
// DROP_3 PLAN.md droplet 3.2 limits this package's exported surface to
// exactly: ArtifactRef (struct), Version (struct), OpenVersionEnd (const),
// and ArtifactRef.String(). Every other type named in SPEC §3.1 (ports,
// Logger, EnrichmentMode, ArtifactKind, ArtifactRefStore, Config,
// ArtifactUpdatePolicy, etc.) lands in later drops alongside the adapters /
// pipelines that need them — see SKETCH §2 boundary invariants and PLAN.md
// 3.2.A1b axis-based scope lock.
package core

// ArtifactRef identifies an artifact (codebase, paper, mixed-content corpus)
// scoped to one branch. The (ArtifactID, Branch) pair is the **two-field
// foundation key** per SPEC §3.1.1; every Hylla type that names an artifact
// composes through ArtifactRef rather than embedding the two fields.
//
// The struct exposes exactly two exported fields and carries no embedded
// types, no unexported state, and no methods beyond String() — anything
// version-window-shaped lives in the separate Version type (see SPEC §3.1.2
// and SPEC §3.1.13 forward-only ingest) so the foundation key keeps its
// two-field shape. SKETCH §5.1 R3 + §9.2 R3 lock this separation; PLAN.md
// 3.2.A1 + 3.2.A3 enforce it.
type ArtifactRef struct {
	// ArtifactID is the artifact's stable identifier — for a Git codebase
	// this is the canonical module / repository path (e.g.
	// "github.com/evanmschultz/hylla-next"). The shape is intentionally
	// loose: a paper artifact uses its DOI, a mixed-content corpus uses a
	// curator-chosen slug. SPEC §3.1.1 defers shape rules to the artifact
	// kind.
	ArtifactID string

	// Branch is the artifact's branch scope (e.g. "main",
	// "polyglot-foundation"). The empty string represents the
	// default-branch / branch-agnostic level and is rendered by String()
	// without the "@branch" suffix per SKETCH §9.3 lock.
	Branch string
}

// String returns the canonical "<ArtifactID>@<Branch>" form when Branch is
// non-empty, and the bare "<ArtifactID>" form (with no "@" suffix) when
// Branch is empty. The empty-Branch elision is locked by SKETCH §9.3 and
// matches the current-tree String() behavior on github.com/evanmschultz/hylla.
//
// Empty-ArtifactID behavior (PLAN.md 3.2.A6 pick recorded here per the
// builder's documentation requirement): String() performs raw concatenation
// following the same elision rule the populated path uses — it never panics,
// never returns a sentinel. ArtifactRef{}.String() therefore == "";
// ArtifactRef{Branch: "main"}.String() == "@main". The degenerate shape is
// representable so the zero-value Go semantics (`var r ArtifactRef`) round
// through String() to the empty string with no error path. Callers that
// require a non-empty ArtifactID validate at their own boundary; this
// package's job is canonical rendering, not validation.
func (r ArtifactRef) String() string {
	if r.Branch == "" {
		return r.ArtifactID
	}
	return r.ArtifactID + "@" + r.Branch
}

// Version bounds an artifact row's validity window via the version_start /
// version_end axis per SPEC §3.1.2 schema invariant. The interval is closed
// on Start and treated as open-at-OpenVersionEnd on End: End == OpenVersionEnd
// signals the row is still current (not yet superseded by a later write).
//
// The struct is intentionally separate from ArtifactRef (NOT bare
// VersionStart / VersionEnd fields on ArtifactRef) per SKETCH §5.1 R3 +
// §9.2 R3 + PLAN.md 3.2.A3: keeping (ArtifactID, Branch) as the two-field
// foundation key from SPEC §3.1.1 means version-window state has to live in
// its own value type. Composition over field-stuffing.
//
// Forward-only ingest per SPEC §3.1.13 means the rebuild only writes
// monotonically-increasing Start values per (ArtifactID, Branch); a later
// write supersedes any open row by closing its End to the new write's
// Start - 1 (or equivalent boundary) and inserting the new row with End =
// OpenVersionEnd. Time-travel reads (as_of_version) project a single
// version through this interval per SPEC §3.1.2 + §3.7. DROP_3 itself
// declares only the type; the storage adapter that ENFORCES forward-only
// lands in a later drop per SKETCH §2.3 / §2.4.
type Version struct {
	// Start is the version at which this row first became current. SPEC
	// §3.1.13 forward-only ingest writes monotonically-increasing Start
	// values per (ArtifactID, Branch).
	Start int64

	// End is the version at which this row stopped being current, or
	// OpenVersionEnd while the row is still current (SPEC §3.1.2 schema
	// invariant: open rows carry End == OpenVersionEnd until a later
	// write closes them).
	End int64
}

// OpenVersionEnd is the sentinel End value used by Version to signal a row
// is still open (not yet superseded). It evaluates to math.MaxInt64 —
// ^uint64(0) >> 1 yields the maximum positive int64 — and the rebuild's
// ingest pipeline (lands in a later drop) writes this value into
// version_end whenever a row has not yet been closed at a later version.
//
// The bit-twiddle form (rather than math.MaxInt64 directly) keeps this
// package importable without pulling math; the test suite asserts the two
// expressions agree so the constant cannot silently drift.
const OpenVersionEnd = int64(^uint64(0) >> 1)
