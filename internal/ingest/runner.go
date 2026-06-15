package ingest

import (
	"context"
	"fmt"
	"os"
	"strconv"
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

// Ingest runs the INCREMENTAL structural ingest for the repository at repoPath
// under the artifact identified by ref. The flow is:
//
//  1. Walk the repository for candidate source files (deterministic order).
//  2. UpsertArtifact so the artifact scope exists before any node/edge write
//     (StoragePort requires the artifact to exist first per §3.1.1).
//  3. Build the stored per-file content-hash map by paginating QueryNodes to
//     exhaustion (existing file_path → FileRawHash for every current node).
//  4. Compute the change set: a walked file is CHANGED when its on-disk
//     core.RawFileHash differs from the stored hash (or it is new); a stored
//     file ABSENT from the walk is REMOVED. Unchanged files are skipped — their
//     nodes are neither re-read, re-parsed, nor re-written.
//  5. DeleteNodesByFilePath(changed ∪ removed) so stale rows are evicted before
//     the changed files' fresh nodes land (and removed files leave no orphans).
//  6. ParseFiles + BuildFile / BuildDoc ONLY for the changed files.
//  7. WriteNodes, then WriteEdges (nodes first so every edge's endpoints exist).
//
// On the FIRST ingest the stored map is empty, so every walked file is treated
// as changed and the run behaves as a full ingest. On a re-ingest after a single
// GDD edit, only the edited file is re-parsed and re-written, making the
// edit→re-ingest cycle cheap.
//
// version is the caller-committed version_start for this ingest (forward-only
// per §3.1.13); the open window {version, OpenVersionEnd} is stamped onto every
// node and edge.
//
// Ingest fails loud at every boundary: a walk error, query error, parse error,
// file-read error, delete error, or storage write error aborts the run with a
// wrapped error. An empty repository (no candidate files) still upserts the
// artifact, then evicts every stored file's nodes (a repo that lost all its
// source converges to an empty graph) and returns nil.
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

	// Stored per-file content hashes (file_path → FileRawHash) from the current
	// graph. Empty on first ingest → every walked file counts as changed.
	storedHashes, err := r.storedFileHashes(ctx, ref)
	if err != nil {
		return fmt.Errorf("ingest: load stored hashes %s: %w", ref, err)
	}

	// Partition the walked set into changed (re-ingest) and unchanged (skip),
	// reading each file once to compute its on-disk raw hash.
	var changedFiles []string
	walked := make(map[string]struct{}, len(files))
	for _, f := range files {
		walked[f] = struct{}{}
		src, err := os.ReadFile(f)
		if err != nil {
			return fmt.Errorf("ingest: read %q: %w", f, err)
		}
		if stored, ok := storedHashes[f]; ok && stored == core.RawFileHash(src) {
			continue // unchanged: skip re-parse + re-write
		}
		changedFiles = append(changedFiles, f)
	}

	// Removed files: stored but no longer present in the walk.
	var removedFiles []string
	for stored := range storedHashes {
		if _, ok := walked[stored]; !ok {
			removedFiles = append(removedFiles, stored)
		}
	}

	// Evict stale nodes for changed + removed files BEFORE re-writing. Empty
	// set is a no-op at the port boundary, so a no-change re-ingest skips the
	// delete cleanly.
	evict := make([]string, 0, len(changedFiles)+len(removedFiles))
	evict = append(evict, changedFiles...)
	evict = append(evict, removedFiles...)
	if len(evict) > 0 {
		if err := r.storage.DeleteNodesByFilePath(ctx, ref, evict); err != nil {
			return fmt.Errorf("ingest: delete stale nodes for %d files %s: %w", len(evict), ref, err)
		}
	}

	if len(changedFiles) == 0 {
		return nil
	}

	// Route the CHANGED files by kind: when a doc parser is wired, markdown /
	// doc files take the doc path; all other files (and ALL files when no doc
	// parser is wired) take the code path.
	codeFiles := changedFiles
	var docFiles []string
	if r.docParser != nil {
		codeFiles = make([]string, 0, len(changedFiles))
		for _, f := range changedFiles {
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

// storedFileHashes returns the per-file content-hash map (file_path →
// FileRawHash) for every CURRENT node in the artifact scope. It paginates
// QueryNodes to exhaustion via the opaque integer-offset cursor — the adapter
// caps each page at its default limit (100), so a single QueryNodes call is NOT
// sufficient for a real repository. The cursor is the base-10 running offset
// (matching the dgraph adapter's parseCursor contract); a short page (fewer rows
// than requested) signals the end of the result set.
//
// FileRawHash is identical across every node sharing a file_path (it is the raw
// hash of the whole file, stamped on the file node and each decl node), so the
// last writer for a given path wins harmlessly. Nodes without a file_path
// (concept / paper rows) are skipped — they have no on-disk file to diff.
func (r *Runner) storedFileHashes(ctx context.Context, ref core.ArtifactRef) (map[string]string, error) {
	const pageSize = 100
	out := make(map[string]string)
	offset := 0
	for {
		nodes, err := r.storage.QueryNodes(ctx, ports.NodeQuery{
			ArtifactRef: ref,
			Limit:       pageSize,
			Cursor:      strconv.Itoa(offset),
		})
		if err != nil {
			return nil, fmt.Errorf("query nodes (offset %d): %w", offset, err)
		}
		for _, n := range nodes {
			if n.Core.FilePath == "" {
				continue
			}
			out[n.Core.FilePath] = n.Core.FileRawHash
		}
		if len(nodes) < pageSize {
			break // final (short) page reached — cursor exhausted
		}
		offset += len(nodes)
	}
	return out, nil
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
