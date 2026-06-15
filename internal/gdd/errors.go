package gdd

import (
	"errors"
	"fmt"

	"github.com/hylla-io/bage/pkg/bage"
)

// Coordinator-level sentinel errors. They are typed so a caller branches on a
// failure CLASS with errors.Is rather than parsing messages. ErrConflict and
// ErrDrift are the two file-leg conditions a GDD edit can hit that the caller
// must treat differently (re-ground vs re-resolve); every other Båge failure
// keeps its bage.Kind, inspectable via bage.KindOf on the returned error.
var (
	// ErrConflict marks a file-leg edit Båge could not resolve against the live
	// bytes — zero or ambiguous region matches (bage.KindConflict). The edit was
	// rejected and nothing was written; the caller must re-ground the region.
	ErrConflict = errors.New("gdd: edit conflict")

	// ErrDrift marks a divergence between the graph and the file. It is returned
	// (a) when Båge rejects on raw_hash drift (bage.KindDrift) — the file changed
	// out from under the anchored offsets — and (b) when the post-commit
	// re-ingest fails to converge the graph to the committed file. Either way the
	// graph cannot be trusted to match the file until re-converged.
	ErrDrift = errors.New("gdd: graph/file drift")
)

// classifyFileErr maps a Båge file-leg error to a coordinator error, branching
// on bage.KindOf (the machine-readable taxonomy) — NEVER on string matching or
// errors.Is sentinel chains. A conflict maps to ErrConflict and a drift to
// ErrDrift (both wrapped so the caller can errors.Is them); every other kind is
// wrapped verbatim, preserving the underlying error so bage.KindOf still
// classifies it on the caller side. phase names the failing two-phase step for
// the message; path names the file.
func classifyFileErr(phase, path string, err error) error {
	switch bage.KindOf(err) {
	case bage.KindConflict:
		return fmt.Errorf("gdd: %s %q: %w: %w", phase, path, ErrConflict, err)
	case bage.KindDrift:
		return fmt.Errorf("gdd: %s %q: %w: %w", phase, path, ErrDrift, err)
	default:
		return fmt.Errorf("gdd: %s %q: %w", phase, path, err)
	}
}
