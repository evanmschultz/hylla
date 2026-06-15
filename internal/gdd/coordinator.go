// Package gdd hosts the graph-driven-development dual-write coordinator: the
// in-process seam that lands a single agent-facing edit in BOTH the working-tree
// file (the source of truth) AND Hylla's graph projection as one all-or-nothing
// operation, with the hard invariant that the graph never drifts from the file
// (BAGE_INTEGRATION_PLAN_ADJUSTMENT.md §0/§1, SPEC §6.7).
//
// Båge owns the FILE leg via its two-phase Prepare/Commit/Rollback contract;
// Hylla owns the GRAPH leg by re-ingesting the changed file so the graph matches
// the new bytes. Ordering is FILE-FIRST — the projection never leads the truth:
// the coordinator commits the file, then re-ingests; a re-ingest failure after a
// committed file is surfaced as drift, never silently swallowed.
//
// The coordinator deliberately does NOT touch git. It mutates only the
// working-tree file (through Båge) and the graph (through re-ingest); the
// developer commits. This keeps the MVP git-only round-trip (graph == file)
// honest without entangling commit timing.
//
// For the MVP this package drives a FULL-FILE re-ingest of the single changed
// file. Incremental, EditResult-driven re-ingest (the §8 write contract +
// tree-sitter ChangedRanges) is a separate drop; the seam here takes the changed
// path so that future swap is a re-implementation of the reIngester, not a
// coordinator change.
package gdd

import (
	"context"
	"errors"
	"fmt"

	"github.com/hylla-io/bage/pkg/bage"
)

// fileEditor is the consumer-side seam over Båge's FILE leg: exactly the
// two-phase verbs the coordinator drives. It is defined here (not imported as a
// concrete type) so the coordinator depends on behavior, not on *bage.Editor,
// and so unit tests can drive the phases with an in-memory fake instead of a
// real on-disk Båge session. *bage.Editor satisfies this interface directly.
type fileEditor interface {
	// Prepare optimistically resolves and stages the edits and durably records
	// the WAL intent, returning a Plan to Commit or Rollback. It mutates no
	// source file.
	Prepare(ctx context.Context, edits []bage.Edit, anchors []bage.FileAnchor) (*bage.Plan, error)
	// Commit atomically writes the staged edits under a per-file lock and
	// returns one EditResult per edit — the write-back contract.
	Commit(plan *bage.Plan) ([]bage.EditResult, error)
	// Rollback discards a prepared-but-uncommitted Plan, leaving the files in
	// their pre-Prepare state.
	Rollback(plan *bage.Plan) error
}

// reIngester is the consumer-side seam over Hylla's GRAPH leg: re-project a
// single changed file into the graph so the graph matches the post-edit bytes.
// The concrete adapter (a single-file run of the ingest Runner) is wired by the
// caller; defining the seam here keeps the gdd package free of any DGraph /
// storage dependency, so the coordinator's logic is unit-testable against a
// fake and the round-trip-with-real-storage test is gated behind
// //go:build integration.
type reIngester interface {
	// Reingest re-projects the file at path into the graph. It must fail loud
	// on any inability to converge the graph to the file.
	Reingest(ctx context.Context, path string) error
}

// GraphEdit is the coordinator's input: a region-anchored edit to land in both
// the file and the graph. It mirrors Båge's Edit/FileAnchor pair (the smallest
// possible payload) without graph identity — the caller has already resolved a
// node_id to its Region + FileAnchor at the coordinator boundary (Båge is
// ID-blind, BAGE_INTEGRATION_PLAN_ADJUSTMENT.md §8a).
//
// Edits and Anchors are passed straight through to bage.Prepare; Path names the
// single working-tree file the edit targets and the file the coordinator
// re-ingests after a successful commit.
type GraphEdit struct {
	// Path is the working-tree file the edit targets — the file re-ingested
	// after a successful Båge commit so the graph matches the new bytes.
	Path string
	// Edits are the region-anchored edits, passed through to bage.Prepare.
	Edits []bage.Edit
	// Anchors are the per-file drift gates, passed through to bage.Prepare.
	Anchors []bage.FileAnchor
}

// Result is the outcome of a successful Apply: the per-edit write-back contract
// Båge returned at commit. It is the §8 write contract a future incremental
// re-ingest will consume; for the MVP it is returned to the caller for
// inspection while the graph leg does a full-file re-ingest.
type Result struct {
	// EditResults is one EditResult per applied edit, in input order.
	EditResults []bage.EditResult
}

// Coordinator drives the dual-write: Båge's file leg (Prepare/Commit/Rollback)
// then Hylla's graph leg (re-ingest the changed file). It holds no mutable state
// — every Apply is self-contained — so a single Coordinator is safe to reuse
// across edits; concurrency safety on the file itself is Båge's per-file lock,
// not the coordinator's concern.
type Coordinator struct {
	editor     fileEditor
	reIngester reIngester
}

// NewCoordinator constructs a Coordinator over a file-leg editor and a graph-leg
// re-ingester. Both seams are required; a nil seam is a programming error
// surfaced as a panic at construction rather than a nil-deref deep inside Apply,
// because there is no meaningful dual-write without both legs wired.
func NewCoordinator(editor fileEditor, ri reIngester) *Coordinator {
	if editor == nil {
		panic("gdd: NewCoordinator: file editor must not be nil")
	}
	if ri == nil {
		panic("gdd: NewCoordinator: re-ingester must not be nil")
	}
	return &Coordinator{editor: editor, reIngester: ri}
}

// Apply lands edit in both the file and the graph as a FILE-FIRST dual-write:
//
//  1. Prepare — Båge optimistically stages the edits + records the WAL intent.
//     A Prepare failure means nothing was written; it is classified and returned.
//  2. Commit — Båge atomically writes the file. A Commit failure triggers a
//     Rollback (best-effort; a rollback error is joined onto the commit error so
//     neither is lost) and the classified commit error is returned.
//  3. Reingest — Hylla re-projects the changed file so the graph matches the new
//     bytes. The file is already committed at this point, so a re-ingest failure
//     is DRIFT (graph != file): it is wrapped in ErrDrift and returned LOUD. The
//     coordinator does NOT roll back the file on a re-ingest failure — the file
//     is the source of truth and stays; the caller must re-converge the graph
//     (e.g. retry re-ingest / Recover), never resurrect stale bytes.
//
// Branching on failure kind uses bage.KindOf (the machine-readable taxonomy),
// never string matching or errors.Is chains: a conflict/drift from Båge maps to
// ErrConflict/ErrDrift; anything else carries its bage.Kind in the wrapped error
// for the caller to inspect via KindOf on the returned error.
func (c *Coordinator) Apply(ctx context.Context, edit GraphEdit) (Result, error) {
	if edit.Path == "" {
		return Result{}, fmt.Errorf("gdd: Apply: edit.Path must be non-empty")
	}
	if len(edit.Edits) == 0 {
		return Result{}, fmt.Errorf("gdd: Apply: edit.Edits must be non-empty")
	}

	plan, err := c.editor.Prepare(ctx, edit.Edits, edit.Anchors)
	if err != nil {
		return Result{}, classifyFileErr("prepare", edit.Path, err)
	}

	results, err := c.editor.Commit(plan)
	if err != nil {
		commitErr := classifyFileErr("commit", edit.Path, err)
		if rbErr := c.editor.Rollback(plan); rbErr != nil {
			// Join so neither the original commit failure nor the rollback
			// failure is lost; the caller sees both causes.
			return Result{}, errors.Join(commitErr, fmt.Errorf("gdd: Apply: rollback after commit failure: %w", rbErr))
		}
		return Result{}, commitErr
	}

	// FILE-FIRST: the file is now durably committed. Re-project it into the
	// graph. A failure here is drift, not a file problem — fail loud.
	if err := c.reIngester.Reingest(ctx, edit.Path); err != nil {
		return Result{}, fmt.Errorf("gdd: Apply: graph drifted from file %q after commit: %w: %w", edit.Path, ErrDrift, err)
	}

	return Result{EditResults: results}, nil
}
