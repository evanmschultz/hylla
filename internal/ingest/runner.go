package ingest

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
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
	// docLoader, when non-nil, routes binary documents (isLoaderPath, e.g. .pdf)
	// through the LOSSLESS doc-loader path (DocLoader.Load → BuildDocLoad →
	// doc.Doc / doc.Page nodes carrying blob refs). Nil by default so a Runner
	// constructed without WithDocLoader preserves the prior behavior exactly:
	// loader-path files (which carry no language tag) simply produce no nodes.
	// Wired via WithDocLoader.
	docLoader DocLoaderPort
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

// DocLoaderPort is the consumer-side seam the runner uses to decompose a binary
// document (today a PDF) into its lossless raw blob plus per-page text + image
// refs. It mirrors ports.DocLoader's Load method but is declared here, in the
// consumer package, per the Go consumer-side-interface idiom and the hexagonal
// invariant: ingest depends on this local interface and a concrete loader (the
// pdfium adapter) satisfies it without ingest importing the adapter. The result
// type IS ports.DocLoadResult — a pure value DTO already in the ports value
// layer, which the hexagonal boundary permits.
type DocLoaderPort interface {
	Load(ctx context.Context, path string, src []byte) (ports.DocLoadResult, error)
}

// WithDocLoader wires a DocLoaderPort so binary documents (isLoaderPath, e.g.
// .pdf) route through the LOSSLESS doc-loader path instead of being skipped.
// Without it, the Runner ingests code (and, with WithDocParser, text docs)
// only, and loader-path files produce no nodes — the option is additive and
// changes no existing behavior when omitted.
func WithDocLoader(dl DocLoaderPort) Option {
	return func(r *Runner) { r.docLoader = dl }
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
//
// Loader-path files (isLoaderPath, e.g. .pdf) with no DocLoader wired (r.docLoader
// == nil) are SILENTLY DROPPED: they carry no language tag and cannot be parsed
// by the code parser, so producing an error or forwarding binary bytes to the code
// parser would be wrong. Wiring WithDocLoader is the only mechanism to ingest them.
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

	// Route the CHANGED files by kind across FOUR paths, checked in priority
	// order per file:
	//
	//   1. loader path  — binary documents (isLoaderPath, e.g. .pdf) when a
	//      DocLoader is wired → BuildDocLoad → doc.Doc / doc.Page (blob refs).
	//      When no DocLoader is wired, loader-path files are DROPPED (no nodes,
	//      no error) — they carry no language tag, cannot be parsed by the code
	//      parser, and forwarding binary bytes would cause a spurious parse error.
	//   2. doc path      — text docs (isDocPath, e.g. .md) when a DocParser is
	//      wired → BuildDoc → doc.File / doc.Section.
	//   3. dep path      — dependency manifests (isDepManifestPath, e.g. go.mod /
	//      go.sum) → BuildDeps → dep.Module nodes on the "manifest" and "lock"
	//      surfaces. Pairs are resolved by directory: the runner finds all go.mod
	//      files among the dep candidates, then reads each go.mod's sibling go.sum
	//      (which may be absent — that is the "missing-lock" drift signal).
	//   4. code path     — everything else → ParseFiles + BuildFile → code.* nodes.
	//
	// A file routes to at most one path. Loader-path files are always excluded from
	// the code path regardless of whether any doc port is wired.
	codeFiles := make([]string, 0, len(changedFiles))
	var docFiles []string
	var loaderFiles []string
	var depFiles []string
	for _, f := range changedFiles {
		switch {
		case isLoaderPath(f):
			if r.docLoader != nil {
				loaderFiles = append(loaderFiles, f)
			}
			// else: loader-path file with no docLoader — silently dropped.
		case r.docParser != nil && isDocPath(f):
			docFiles = append(docFiles, f)
		case isDepManifestPath(f):
			depFiles = append(depFiles, f)
		default:
			codeFiles = append(codeFiles, f)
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

	for _, path := range loaderFiles {
		src, err := os.ReadFile(path)
		if err != nil {
			return fmt.Errorf("ingest: read doc %q: %w", path, err)
		}
		loaded, err := r.docLoader.Load(ctx, path, src)
		if err != nil {
			return fmt.Errorf("ingest: load doc %q: %w", path, err)
		}
		rel := fileRel(ports.ParsedFile{Path: path}, ref)
		res := BuildDocLoad(rel, path, loaded, src, ref, ver, now)
		allNodes = append(allNodes, res.nodes...)
		allEdges = append(allEdges, res.edges...)
	}

	// Dep path — dependency-manifest pairs (go.mod + optional go.sum).
	//
	// Strategy: collect the set of unique directories containing at least one
	// changed dep-manifest file, then process each directory's go.mod + go.sum
	// pair in full. Processing a directory when only go.sum changed (not go.mod)
	// is safe because the eviction step above already removed all dep nodes keyed
	// to that go.sum; rewriting them from the current file state converges to a
	// fresh, consistent snapshot.
	//
	// go.sum may be absent (no lock file yet, or a module root with only go.mod) —
	// in that case BuildDeps receives empty sumSrc and emits zero lock nodes. That
	// absence is exactly the "missing-lock" drift signal surfaced downstream by
	// DepDrift (ports.DriftMissingLock).
	if len(depFiles) > 0 {
		// Collect unique directory paths that have at least one changed dep file.
		depDirs := make(map[string]struct{}, len(depFiles))
		for _, f := range depFiles {
			depDirs[filepath.Dir(f)] = struct{}{}
		}

		for dir := range depDirs {
			modPath := filepath.Join(dir, "go.mod")
			sumPath := filepath.Join(dir, "go.sum")

			modSrc, err := os.ReadFile(modPath)
			if err != nil {
				return fmt.Errorf("ingest: read dep manifest %q: %w", modPath, err)
			}

			// go.sum may legitimately be absent (missing-lock drift signal); in
			// that case sumSrc is nil and BuildDeps emits zero lock nodes without error.
			var sumSrc []byte
			if rawSum, err := os.ReadFile(sumPath); err == nil {
				sumSrc = rawSum
			} else if !os.IsNotExist(err) {
				return fmt.Errorf("ingest: read dep lock %q: %w", sumPath, err)
			}

			modRel := fileRel(ports.ParsedFile{Path: modPath}, ref)
			sumRel := fileRel(ports.ParsedFile{Path: sumPath}, ref)

			res, err := BuildDeps(modRel, sumRel, modSrc, sumSrc, ref, ver, now)
			if err != nil {
				return fmt.Errorf("ingest: build deps from %q: %w", modPath, err)
			}

			// Stamp FilePath and FileRawHash on each node so the incremental model
			// can evict stale dep nodes by file path on the next ingest. Manifest
			// nodes key to the go.mod absolute path; lock nodes key to go.sum.
			// Without these fields, storedFileHashes would never see dep nodes
			// (it skips nodes with an empty FilePath), and DeleteNodesByFilePath
			// would never evict them on re-ingest.
			modRawHash := string(core.RawFileHash(modSrc))
			sumRawHash := ""
			if len(sumSrc) > 0 {
				sumRawHash = string(core.RawFileHash(sumSrc))
			}
			for i := range res.nodes {
				if res.nodes[i].DepExt != nil && res.nodes[i].DepExt.Surface == "manifest" {
					res.nodes[i].Core.FilePath = modPath
					res.nodes[i].Core.FileRawHash = modRawHash
				} else if res.nodes[i].DepExt != nil && res.nodes[i].DepExt.Surface == "lock" {
					res.nodes[i].Core.FilePath = sumPath
					res.nodes[i].Core.FileRawHash = sumRawHash
				}
			}

			allNodes = append(allNodes, res.nodes...)
			// BuildDeps emits no edges (drift JOIN is a query-time operation).
		}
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
