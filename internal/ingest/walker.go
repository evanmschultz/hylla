package ingest

import (
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
)

// isDepManifestPath reports whether path is a dependency-manifest file that the
// dep ingest route should process. Currently this is Go module files: go.mod
// (the manifest surface) and go.sum (the lock surface). Neither file has a
// langIDForPath result nor qualifies as a doc or loader file, so without this
// predicate both would be silently skipped by the walker — and BuildDeps would
// never be called, leaving the artifact with zero dep.Module nodes.
//
// The check is basename-only so a go.sum nested at any depth below the walk
// root is included. This mirrors the walker's primary langIDForPath check,
// which is also basename/extension-based.
func isDepManifestPath(path string) bool {
	base := filepath.Base(path)
	return base == "go.mod" || base == "go.sum"
}

// skipDirs is the set of directory basenames the walker prunes entirely. These
// hold version-control metadata, vendored / installed third-party code, and
// build output — none of which is part of the repository's own source graph.
// Pruning them at the directory level (not per-file) keeps the walk cheap on
// large trees.
var skipDirs = map[string]struct{}{
	".git":         {},
	"vendor":       {},
	"node_modules": {},
	".hg":          {},
	".svn":         {},
}

// WalkRepo enumerates the candidate source files under root in deterministic
// sorted order. It returns ABSOLUTE filesystem paths so the caller can hand them
// straight to ports.ParserPort.ParseFiles (which requires absolute paths).
//
// Traversal rules:
//   - Directories named in skipDirs are pruned wholesale (SkipDir).
//   - Hidden directories (basename starting ".") are pruned, except the root
//     itself — a user may legitimately ingest a dot-prefixed directory by
//     naming it as root, but nested hidden dirs (.cache, .idea, …) are noise.
//   - Regular files whose extension maps to a known language (langIDForPath !=
//     "") are collected; everything else is skipped. This keeps the candidate
//     set to parseable source and avoids feeding binary / unknown files to the
//     parser.
//
// The returned slice is sorted lexicographically so two ingests of the same tree
// produce the same order — a prerequisite for the deterministic node IDs the
// builder derives and for reproducible writes.
//
// WalkRepo fails loud: a filesystem error encountered mid-walk (permission
// denied, vanished file) aborts the whole walk with a wrapped error rather than
// silently skipping, so a partial ingest never masquerades as a complete one.
func WalkRepo(root string) ([]string, error) {
	absRoot, err := filepath.Abs(root)
	if err != nil {
		return nil, fmt.Errorf("ingest: resolve root %q: %w", root, err)
	}
	info, err := os.Stat(absRoot)
	if err != nil {
		return nil, fmt.Errorf("ingest: stat root %q: %w", absRoot, err)
	}
	if !info.IsDir() {
		return nil, fmt.Errorf("ingest: root %q is not a directory", absRoot)
	}

	var files []string
	walkErr := filepath.WalkDir(absRoot, func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			return fmt.Errorf("ingest: walk %q: %w", path, err)
		}
		if d.IsDir() {
			if path == absRoot {
				return nil
			}
			name := d.Name()
			if _, skip := skipDirs[name]; skip {
				return fs.SkipDir
			}
			if strings.HasPrefix(name, ".") {
				return fs.SkipDir
			}
			return nil
		}
		// Collect a file when it is parseable source (langIDForPath != ""), a
		// text doc routed to the structural doc-parser path (isDocPath), a
		// binary document routed to the LOSSLESS doc-loader path (isLoaderPath,
		// e.g. .pdf — which has no language tag and would otherwise be skipped),
		// or a dependency manifest file (isDepManifestPath, e.g. go.mod / go.sum)
		// routed to the dep ingest path.
		// The runner decides per file which port handles it; the walker only
		// needs to surface every candidate for any of the four routes.
		if langIDForPath(path) != "" || isDocPath(path) || isLoaderPath(path) || isDepManifestPath(path) {
			files = append(files, path)
		}
		return nil
	})
	if walkErr != nil {
		return nil, walkErr
	}

	sort.Strings(files)
	return files, nil
}
