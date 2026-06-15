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
	// docParser, when non-nil, routes markdown / doc files (isDocPath) through
	// the doc ingest path (BuildDoc → doc.File / doc.Section nodes). Nil by
	// default so a Runner constructed without WithDocParser preserves the prior
	// code-only behavior exactly: doc files then fall through to the code parser
	// as before. Wired via WithDocParser.
	docParser DocParserPort
	// now supplies the wall-clock timestamp stamped onto nodes and artifact
	// metadata. Injected (not time.Now directly) so tests pin a deterministic
	// clock. Defaults to time.Now via NewRunner.
	now func() time.Time
}

// Option configures a Runner at construction. Options are applied in order by
// NewRunner after the required ports are set.
type Option func(*Runner)

// WithDocParser wires a DocParserPort so markdown / doc files route through the
// doc ingest path instead of the code parser. Without it, the Runner ingests
// code only and doc files continue through the code parser as before — the
// option is additive and changes no existing behavior when omitted.
func WithDocParser(dp DocParserPort) Option {
	return func(r *Runner) { r.docParser = dp }
}

// NewRunner constructs a Runner with the given parser and storage ports. Both
// are required; a nil port is a programming error surfaced as a panic at
// construction rather than a nil-deref deep inside Ingest, because there is no
// meaningful ingest without both seams wired.
func NewRunner(parser ports.ParserPort, storage ports.StoragePort, opts ...Option) *Runner {
	if parser == nil {
		panic("ingest: NewRunner: parser port must not be nil")
	}
	if storage == nil {
		panic("ingest: NewRunner: storage port must not be nil")
	}
	r := &Runner{
		parser:  parser,
		storage: storage,
		now:     func() time.Time { return time.Now().UTC() },
	}
	for _, opt := range opts {
		opt(r)
	}
	return r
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

	// Route by file kind: when a doc parser is wired, markdown / doc files take
	// the doc path; all other files (and ALL files when no doc parser is wired)
	// take the code path. The code path is byte-for-byte unchanged.
	codeFiles := files
	var docFiles []string
	if r.docParser != nil {
		codeFiles = codeFiles[:0]
		for _, f := range files {
			if isDocPath(f) {
				docFiles = append(docFiles, f)
			} else {
				codeFiles = append(codeFiles, f)
			}
		}
	}

	var allNodes []ports.Node
	var allEdges []ports.Edge

	if len(codeFiles) > 0 {
		parsed, err := r.parser.ParseFiles(ctx, codeFiles)
		if err != nil {
			return fmt.Errorf("ingest: parse %d files: %w", len(codeFiles), err)
		}
		for _, pf := range parsed {
			src, err := os.ReadFile(pf.Path)
			if err != nil {
				return fmt.Errorf("ingest: read %q: %w", pf.Path, err)
			}
			res := BuildFile(pf, src, ref, ver, now)
			allNodes = append(allNodes, res.nodes...)
			allEdges = append(allEdges, res.edges...)
		}
	}

	for _, path := range docFiles {
		src, err := os.ReadFile(path)
		if err != nil {
			return fmt.Errorf("ingest: read doc %q: %w", path, err)
		}
		sections, err := r.docParser.ParseDoc(ctx, path, src)
		if err != nil {
			return fmt.Errorf("ingest: parse doc %q: %w", path, err)
		}
		rel := fileRel(ports.ParsedFile{Path: path}, ref)
		res := BuildDoc(rel, path, sections, src, ref, ver, now)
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
