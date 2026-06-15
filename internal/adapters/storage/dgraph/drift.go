// Package dgraph — drift.go implements ports.DriftChecker for the DGraph
// storage adapter. DepDrift executes a DQL query that fetches every dep.*
// node for the supplied artifact, then performs the cross-surface JOIN in Go:
// manifest entries are paired against lock entries by module name, and any
// discrepancy becomes a DriftFinding.
//
// Why Go-side JOIN rather than a DQL GROUP BY:
//
//	DGraph does not expose a native GROUP BY aggregate. A DQL query returns all
//	matching rows; grouping by dep_name and comparing dep_surface values is
//	simpler, faster, and easier to test in Go than a multi-block DQL workaround.
//	The result set is bounded by the number of dep nodes for a single artifact
//	(typically hundreds, not millions) so the in-process grouping is safe.
//
// Authoritative source: Hylla vuln-JOIN differentiator (ports/drift.go §DriftChecker).
package dgraph

import (
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"strconv"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// depDriftDQL returns the DQL query that fetches all current dep.* nodes for
// the given ArtifactRef. Pure function — no client — so the shape is testable
// without a live server.
//
// Filter rationale:
//   - eq(artifact_id, $aid) scopes the fetch to the artifact per §1.1.16
//     scope-gate invariant; no unscoped full-graph scan is ever permitted.
//   - eq(branch, $br) scopes the fetch to the branch, mirroring the mandatory
//     (artifact_id, branch) scope gate used throughout ReadNode/QueryNodes.
//     Without this filter a multi-branch artifact cross-joins dep nodes across
//     branches and reports bogus drift — a dep on branch "dev" at v1.1.0 would
//     pollute the "main" branch's drift report.
//   - eq(version_end, <OpenVersionEnd>) restricts results to current rows;
//     historical dep rows must not participate in the drift check.
//   - The kind prefix filter is applied in Go after fetch rather than via a
//     DQL starts_with because DGraph's eq filter on an @index(hash) predicate
//     is the cheapest first hit; the dep_name @index(exact) filter then
//     narrows within that set. A starts_with DQL filter would require a
//     term-trigram index on kind, which we have not committed to.
func depDriftDQL(ref core.ArtifactRef) (string, map[string]string) {
	// The query uses DGraph named variables ($aid, $br, $vend) so the scope and
	// version constraints are server-evaluated. Neither artifactID nor branch is
	// interpolated into the query string — they are bound via the vars map —
	// so this const-style string literal is safe against injection.
	const q = `query depDrift($aid: string, $br: string, $vend: int) {
  rows(func: eq(artifact_id, $aid)) @filter(eq(branch, $br) AND eq(version_end, $vend)) {
    kind
    dep_name
    dep_version
    dep_surface
    dep_ecosystem
  }
}`
	vars := map[string]string{
		"$aid":  ref.ArtifactID,
		"$br":   ref.Branch,
		"$vend": strconv.FormatInt(core.OpenVersionEnd, 10),
	}
	return q, vars
}

// DepDrift implements ports.DriftChecker.DepDrift. It fetches all dep.* nodes
// for the artifact scoped to the given (artifact_id, branch) pair, groups them
// by (dep_name, dep_ecosystem) across surfaces, and returns a deterministic,
// sorted slice of DriftFinding values describing every cross-surface discrepancy.
//
// Three DriftKind variants are detected:
//
//   - DriftVersionMismatch: a module appears on both "manifest" and "lock"
//     surfaces but with different version strings.
//   - DriftMissingLock: a module appears on the "manifest" surface but not on
//     the "lock" surface — the lockfile was not regenerated after the manifest
//     was edited.
//   - DriftOrphanLock: a module appears on the "lock" surface but not on the
//     "manifest" surface — a stale lockfile entry that should be pruned.
//
// Both ref.ArtifactID and ref.Branch must be non-empty (fail-loud per
// [[fail-loud-always]]); an unscoped or branch-less query would scan the wrong
// node set and violate §1.1.16. The branch filter mirrors ReadNode's Branch
// check (query.go ~line 63) so cross-branch contamination is server-side blocked.
//
// The returned slice is sorted by (Module, Kind) for deterministic output;
// callers must not rely on insertion order.
//
// Row order determinism: before grouping, envelope.Rows are sorted by
// (dep_name, dep_surface, dep_version). This makes the "last row wins per
// surface" behaviour on any duplicate (name, ecosystem, surface) row
// deterministic regardless of DGraph return order.
func (a *Adapter) DepDrift(ctx context.Context, ref core.ArtifactRef) ([]ports.DriftFinding, error) {
	if err := a.checkOpen(); err != nil {
		return nil, err
	}
	if ref.ArtifactID == "" {
		return nil, fmt.Errorf("dgraph: DepDrift: ArtifactID must be non-empty")
	}
	if ref.Branch == "" {
		return nil, fmt.Errorf("dgraph: DepDrift: Branch must be non-empty")
	}
	if a.client == nil {
		return nil, fmt.Errorf("dgraph: DepDrift: %w", errClientNotInitialized)
	}

	dql, vars := depDriftDQL(ref)

	txn := a.client.NewReadOnlyTxn()
	defer txn.Discard(ctx)

	resp, err := txn.QueryWithVars(ctx, dql, vars)
	if err != nil {
		return nil, fmt.Errorf("dgraph: DepDrift: query: %w", err)
	}

	// The envelope wraps dep rows alongside any non-dep rows (the DQL fetches
	// all current rows for the artifact without a kind filter). We project only
	// dep.* rows in the loop below.
	var envelope struct {
		Rows []struct {
			Kind         string `json:"kind"`
			DepName      string `json:"dep_name"`
			DepVersion   string `json:"dep_version"`
			DepSurface   string `json:"dep_surface"`
			DepEcosystem string `json:"dep_ecosystem"`
		} `json:"rows"`
	}
	if len(resp.Json) > 0 {
		if err := json.Unmarshal(resp.Json, &envelope); err != nil {
			return nil, fmt.Errorf("dgraph: DepDrift: decode: %w", err)
		}
	}

	// Sort rows deterministically before grouping so "last row wins per surface"
	// on any duplicate (name, ecosystem, surface) triple is stable regardless of
	// DGraph return order. Primary key: dep_name; secondary: dep_surface; tertiary:
	// dep_version. This is the canonicalisation step noted in the DepDrift Godoc.
	sort.Slice(envelope.Rows, func(i, j int) bool {
		ri, rj := envelope.Rows[i], envelope.Rows[j]
		if ri.DepName != rj.DepName {
			return ri.DepName < rj.DepName
		}
		if ri.DepSurface != rj.DepSurface {
			return ri.DepSurface < rj.DepSurface
		}
		return ri.DepVersion < rj.DepVersion
	})

	// moduleKey groups manifest and lock rows for the same logical dependency.
	// Ecosystem is part of the key so a module name that appears in both "go"
	// and "npm" ecosystems is not falsely joined.
	type moduleKey struct {
		Name      string
		Ecosystem string
	}
	type surfaces struct {
		ManifestVersion string
		LockVersion     string
	}

	grouped := make(map[moduleKey]*surfaces)
	for _, row := range envelope.Rows {
		// Skip non-dep rows — the DQL fetches all version_end==open rows and
		// we filter kind client-side rather than building a DQL kind filter
		// (see depDriftDQL docstring for rationale).
		if len(row.Kind) < 4 || row.Kind[:4] != "dep." {
			continue
		}
		if row.DepName == "" {
			// Malformed dep node — skip rather than treating "" as a valid name.
			continue
		}
		k := moduleKey{Name: row.DepName, Ecosystem: row.DepEcosystem}
		s := grouped[k]
		if s == nil {
			s = &surfaces{}
			grouped[k] = s
		}
		switch row.DepSurface {
		case "manifest":
			s.ManifestVersion = row.DepVersion
		case "lock":
			s.LockVersion = row.DepVersion
		}
	}

	// Compute findings from the grouped surfaces.
	findings := make([]ports.DriftFinding, 0)
	for k, s := range grouped {
		switch {
		case s.ManifestVersion != "" && s.LockVersion != "" && s.ManifestVersion != s.LockVersion:
			// Both surfaces present with differing versions.
			findings = append(findings, ports.DriftFinding{
				Module:          k.Name,
				Ecosystem:       k.Ecosystem,
				ManifestVersion: s.ManifestVersion,
				LockVersion:     s.LockVersion,
				Kind:            ports.DriftVersionMismatch,
			})
		case s.ManifestVersion != "" && s.LockVersion == "":
			// Manifest declares the module; lock does not.
			findings = append(findings, ports.DriftFinding{
				Module:          k.Name,
				Ecosystem:       k.Ecosystem,
				ManifestVersion: s.ManifestVersion,
				LockVersion:     "",
				Kind:            ports.DriftMissingLock,
			})
		case s.ManifestVersion == "" && s.LockVersion != "":
			// Lock carries the module; manifest does not.
			findings = append(findings, ports.DriftFinding{
				Module:          k.Name,
				Ecosystem:       k.Ecosystem,
				ManifestVersion: "",
				LockVersion:     s.LockVersion,
				Kind:            ports.DriftOrphanLock,
			})
			// s.ManifestVersion == s.LockVersion && both non-empty → no drift; skip.
		}
	}

	// Sort for deterministic output: primary key Module, secondary key Kind.
	// Callers receive a stable ordering regardless of DGraph row retrieval order.
	sort.Slice(findings, func(i, j int) bool {
		if findings[i].Module != findings[j].Module {
			return findings[i].Module < findings[j].Module
		}
		return string(findings[i].Kind) < string(findings[j].Kind)
	})

	return findings, nil
}
