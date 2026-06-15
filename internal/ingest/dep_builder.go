package ingest

// dep_builder.go — pure transform from go.mod + go.sum content into dep.Module
// nodes on the "manifest" and "lock" surfaces respectively.
//
// WHY TWO SURFACES: emitting one node per go.mod require directive (Surface =
// "manifest") and one node per distinct module@version line in go.sum (Surface =
// "lock") is what makes the manifest-vs-lock drift JOIN possible downstream. A
// version-mismatch, a missing lock entry, or an orphan lock entry all surface as
// structural JOIN gaps between the two sets — no version-string comparison logic
// lives in this builder; it only emits data.
//
// golang.org/x/mod is NOT in go.mod for this repo, so this file hand-parses both
// files with bufio/strings. If x/mod is added in the future, replace the hand-
// parsing with modfile.Parse for richer error recovery. The hand-parser covers:
//   - go.mod: single-line require directives and parenthesised require blocks,
//     stripping "// indirect" comments.
//   - go.sum: collapse the two hash lines per module@version (the module-zip hash
//     and the go.mod-only hash suffixed with "/go.mod") into ONE lock node per
//     distinct module@version pair.

import (
	"bufio"
	"bytes"
	"fmt"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// BuildDeps is the pure transform for the dependency ingest path. Given the raw
// contents of a go.mod file (modSrc), a go.sum file (sumSrc), the artifact-
// relative paths of those files (modRelPath, sumRelPath) for node-ID derivation,
// the owning artifact ref, and the caller's version + timestamp, it returns a
// buildResult carrying:
//
//   - one dep.Module node per "require" directive in go.mod (Surface = "manifest"),
//   - one dep.Module node per distinct module@version in go.sum (Surface = "lock";
//     the "/go.mod" hash-line duplicate is collapsed so each module@version appears
//     exactly once).
//
// No edges are emitted by this builder — the drift-check JOIN lives in a
// later drop and operates over storage queries, not ingest-time graph edges.
//
// Determinism: BuildDeps performs no I/O and reads no clock; identical inputs
// produce identical outputs, keeping the builder table-testable in isolation from
// any storage adapter.
//
// modSrc or sumSrc may be nil / empty; in either case the corresponding surface
// emits zero nodes without error (a module with no go.sum yet, or a query that
// only needs one surface).
func BuildDeps(
	modRelPath string,
	sumRelPath string,
	modSrc []byte,
	sumSrc []byte,
	ref core.ArtifactRef,
	version core.Version,
	now time.Time,
) (buildResult, error) {
	manifestNodes, err := buildManifestNodes(modRelPath, modSrc, ref, version, now)
	if err != nil {
		return buildResult{}, fmt.Errorf("dep_builder: parse go.mod: %w", err)
	}

	lockNodes, err := buildLockNodes(sumRelPath, sumSrc, ref, version, now)
	if err != nil {
		return buildResult{}, fmt.Errorf("dep_builder: parse go.sum: %w", err)
	}

	all := make([]ports.Node, 0, len(manifestNodes)+len(lockNodes))
	all = append(all, manifestNodes...)
	all = append(all, lockNodes...)

	return buildResult{nodes: all, edges: nil}, nil
}

// depNodeID derives a stable, deterministic node ID for a dep.Module node from
// the surface-specific file's relative path, the module name, and the version.
// Format: "<file-rel>#dep/<name>@<version>". The file-rel anchors the ID to the
// artifact's file tree so nodes from different artifacts never collide even when
// they name the same module. The "#dep/" prefix is distinct from "#file", "#doc",
// and "#doc/" so dep IDs never shadow code or doc IDs in the same artifact.
func depNodeID(fileRel, name, version string) string {
	return fileRel + "#dep/" + name + "@" + version
}

// buildManifestNodes parses a go.mod file and returns one dep.Module node per
// "require" directive. Both single-line and parenthesised block forms are
// handled; "// indirect" comments are stripped from each entry. Lines that do
// not start with "require" (module, go, replace, exclude, retract, toolchain
// directives, blank lines, and comments) are skipped.
//
// modSrc may be nil or empty — in that case zero nodes are returned.
func buildManifestNodes(
	modRelPath string,
	modSrc []byte,
	ref core.ArtifactRef,
	version core.Version,
	now time.Time,
) ([]ports.Node, error) {
	if len(modSrc) == 0 {
		return nil, nil
	}

	type entry struct {
		name    string
		version string
		index   int
	}
	var entries []entry

	sc := bufio.NewScanner(bytes.NewReader(modSrc))
	inBlock := false
	for sc.Scan() {
		line := strings.TrimSpace(sc.Text())
		// Strip inline comments for easier token splitting.
		if i := strings.Index(line, "//"); i >= 0 {
			line = strings.TrimSpace(line[:i])
		}
		if line == "" {
			continue
		}

		switch {
		case line == "require (":
			inBlock = true
		case inBlock && line == ")":
			inBlock = false
		case inBlock:
			// Inside a require block: lines are "<module> <version>".
			parts := strings.Fields(line)
			if len(parts) >= 2 {
				entries = append(entries, entry{name: parts[0], version: parts[1], index: len(entries)})
			}
		case strings.HasPrefix(line, "require "):
			// Single-line: "require <module> <version>".
			rest := strings.TrimSpace(strings.TrimPrefix(line, "require "))
			parts := strings.Fields(rest)
			if len(parts) >= 2 {
				entries = append(entries, entry{name: parts[0], version: parts[1], index: len(entries)})
			}
		}
	}
	if err := sc.Err(); err != nil {
		return nil, fmt.Errorf("scanning go.mod: %w", err)
	}

	nodes := make([]ports.Node, 0, len(entries))
	for _, e := range entries {
		id := depNodeID(modRelPath, e.name, e.version)
		nodes = append(nodes, ports.Node{
			Core: ports.NodeCore{
				ID:          id,
				ArtifactRef: ref,
				Version:     version,
				Kind:        "dep.Module",
				// Content is the "<name> <version>" representation so a consumer
				// has a human-readable record of the exact require line.
				Content:   e.name + " " + e.version,
				CreatedAt: now,
				UpdatedAt: now,
			},
			DepExt: &ports.DepNodeExt{
				Name:      e.name,
				Version:   e.version,
				Surface:   "manifest",
				Ecosystem: "go",
			},
		})
	}
	return nodes, nil
}

// buildLockNodes parses a go.sum file and returns one dep.Module node per
// distinct module@version pair. go.sum contains TWO hash lines per module:
// one for the module zip (e.g. "github.com/foo/bar v1.2.3 h1:…") and one for
// just the go.mod file (e.g. "github.com/foo/bar v1.2.3/go.mod h1:…"). This
// function collapses both into a single lock node per module@version pair by
// normalising the version field: a version token ending in "/go.mod" is stripped
// of that suffix so that both lines resolve to the same key and only one node is
// emitted.
//
// sumSrc may be nil or empty — in that case zero nodes are returned.
func buildLockNodes(
	sumRelPath string,
	sumSrc []byte,
	ref core.ArtifactRef,
	version core.Version,
	now time.Time,
) ([]ports.Node, error) {
	if len(sumSrc) == 0 {
		return nil, nil
	}

	// seen deduplicates module@version pairs: key = "<name>@<version>".
	seen := make(map[string]struct{})
	// nodes are accumulated in file-order (first occurrence of each pair).
	var nodes []ports.Node

	sc := bufio.NewScanner(bytes.NewReader(sumSrc))
	for sc.Scan() {
		line := strings.TrimSpace(sc.Text())
		if line == "" || strings.HasPrefix(line, "//") {
			continue
		}
		// go.sum format: "<module> <version>[/go.mod] <hash>"
		parts := strings.Fields(line)
		if len(parts) < 3 {
			continue
		}
		name := parts[0]
		ver := parts[1]
		// Collapse the "/go.mod" suffix so both hash lines for the same
		// module@version are treated as one lock entry.
		ver = strings.TrimSuffix(ver, "/go.mod")

		key := name + "@" + ver
		if _, dup := seen[key]; dup {
			continue
		}
		seen[key] = struct{}{}

		id := depNodeID(sumRelPath, name, ver)
		nodes = append(nodes, ports.Node{
			Core: ports.NodeCore{
				ID:          id,
				ArtifactRef: ref,
				Version:     version,
				Kind:        "dep.Module",
				// Content carries "<name> <version>" — the lock-file identity
				// tuple a drift checker or vuln JOIN query would display.
				Content:   name + " " + ver,
				CreatedAt: now,
				UpdatedAt: now,
			},
			DepExt: &ports.DepNodeExt{
				Name:      name,
				Version:   ver,
				Surface:   "lock",
				Ecosystem: "go",
			},
		})
	}
	if err := sc.Err(); err != nil {
		return nil, fmt.Errorf("scanning go.sum: %w", err)
	}

	return nodes, nil
}
