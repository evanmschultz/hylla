package ingest

import (
	"context"
	"fmt"
	"os"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Runner orchestrates the structural ingest pipeline. It depends ONLY on the two
// port interfaces — ports.ParserPort for turning source files into ParsedFile
// DTOs and ports.StoragePort for persisting the resulting graph — never on a
// concrete adapter, per the hexagonal invariant (SPEC §1.1.5). Concrete adapters
// (bage parser, DGraph storage) are injected by the caller; the Runner is
// adapter-agnostic and testable against in-memory fakes.
type Runner struct {
	parser  ports.ParserPort
	storage ports.StoragePort
	// now supplies the wall-clock timestamp stamped onto nodes and artifact
	// metadata. Injected (not time.Now directly) so tests pin a deterministic
	// clock. Defaults to time.Now via NewRunner.
	now func() time.Time
}

// NewRunner constructs a Runner with the given parser and storage ports. Both
// are required; a nil port is a programming error surfaced as a panic at
// construction rather than a nil-deref deep inside Ingest, because there is no
// meaningful ingest without both seams wired.
func NewRunner(parser ports.ParserPort, storage ports.StoragePort) *Runner {
	if parser == nil {
		panic("ingest: NewRunner: parser port must not be nil")
	}
	if storage == nil {
		panic("ingest: NewRunner: storage port must not be nil")
	}
	return &Runner{
		parser:  parser,
		storage: storage,
		now:     func() time.Time { return time.Now().UTC() },
	}
}

// Ingest runs the full structural ingest for the repository at repoPath under
// the artifact identified by ref. The flow is:
//
//  1. Walk the repository for candidate source files (deterministic order).
//  2. UpsertArtifact so the artifact scope exists before any node/edge write
//     (StoragePort requires the artifact to exist first per §3.1.1).
//  3. ParseFiles in one batch to obtain ParsedFile DTOs.
//  4. For each parsed file, read its raw bytes and run the pure BuildFile
//     transform to produce nodes + edges.
//  5. WriteNodes, then WriteEdges (nodes first so every edge's endpoints exist).
//
// version is the caller-committed version_start for this ingest (forward-only
// per §3.1.13); the open window {version, OpenVersionEnd} is stamped onto every
// node and edge.
//
// Ingest fails loud at every boundary: a walk error, parse error, file-read
// error, or storage write error aborts the run with a wrapped error. An empty
// repository (no candidate files) is NOT an error — the artifact is upserted and
// the run returns nil, so re-ingesting a repository that lost all its source is
// a valid no-op rather than a failure.
func (r *Runner) Ingest(ctx context.Context, repoPath string, ref core.ArtifactRef, version int64) error {
	if ref.ArtifactID == "" {
		return fmt.Errorf("ingest: Ingest: ref.ArtifactID must be non-empty")
	}

	files, err := WalkRepo(repoPath)
	if err != nil {
		return fmt.Errorf("ingest: walk %q: %w", repoPath, err)
	}

	now := r.now()
	ver := core.Version{Start: version, End: core.OpenVersionEnd}

	if err := r.storage.UpsertArtifact(ctx, ref, ports.ArtifactMeta{
		IngestTimestamp: now,
		ContentHash:     r.contentHash(files, ref),
	}); err != nil {
		return fmt.Errorf("ingest: upsert artifact %s: %w", ref, err)
	}

	if len(files) == 0 {
		return nil
	}

	parsed, err := r.parser.ParseFiles(ctx, files)
	if err != nil {
		return fmt.Errorf("ingest: parse %d files: %w", len(files), err)
	}

	var allNodes []ports.Node
	var allEdges []ports.Edge
	for _, pf := range parsed {
		src, err := os.ReadFile(pf.Path)
		if err != nil {
			return fmt.Errorf("ingest: read %q: %w", pf.Path, err)
		}
		res := BuildFile(pf, src, ref, ver, now)
		allNodes = append(allNodes, res.nodes...)
		allEdges = append(allEdges, res.edges...)
	}

	// Deterministic write order independent of walk/parse timing.
	sortNodesByID(allNodes)

	if err := r.storage.WriteNodes(ctx, allNodes); err != nil {
		return fmt.Errorf("ingest: write %d nodes: %w", len(allNodes), err)
	}
	if len(allEdges) > 0 {
		if err := r.storage.WriteEdges(ctx, allEdges); err != nil {
			return fmt.Errorf("ingest: write %d edges: %w", len(allEdges), err)
		}
	}
	return nil
}

// contentHash derives the artifact ContentHash from the artifact-relative paths
// of the walked file set. It reuses the pure contentHashForArtifact helper after
// converting absolute walk paths to artifact-relative form so the hash is
// machine-independent (the same repository ingested on two machines with
// different checkout roots yields the same ContentHash).
func (r *Runner) contentHash(files []string, ref core.ArtifactRef) string {
	rels := make([]string, len(files))
	for i, f := range files {
		rels[i] = fileRel(ports.ParsedFile{Path: f}, ref)
	}
	return contentHashForArtifact(rels)
}
