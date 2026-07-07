package main

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"time"

	"github.com/evanmschultz/laslig"
	"github.com/spf13/cobra"

	"github.com/evanmschultz/hylla/internal/adapters/parser/bage"
	"github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/config"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/gdd"
	"github.com/evanmschultz/hylla/internal/ingest"

	bagelib "github.com/hylla-io/bage/pkg/bage"
)

// editCoordinator is the consumer-side seam the edit subcommand drives. The
// production wiring constructs a real gdd.Coordinator over the Båge editor and
// the DGraph-backed re-ingester; unit tests substitute a stub so the command
// wiring is exercised without a live DGraph or on-disk Båge session.
// Defined here (the only consumer) per the hexagonal interface-at-the-consumer
// rule.
type editCoordinator interface {
	// Apply lands the GraphEdit in the file and graph as a FILE-FIRST dual-write.
	Apply(ctx context.Context, edit gdd.GraphEdit) (gdd.Result, error)
}

// editParams bundles the parsed flag values the edit command threads to its
// seam — one small struct avoids a long positional argument list.
type editParams struct {
	// FilePath is the absolute or relative working-tree path to the target file.
	FilePath string
	// Line is the 1-based line number to replace (exactly one of Line/LineRange
	// must be supplied; for the MVP only Line is wired).
	Line int
	// NewText is the replacement text for the targeted line.
	NewText string
	// ArtifactID is the artifact scope for the post-edit re-ingest.
	ArtifactID string
	// Branch is the branch scope for the post-edit re-ingest (empty = default branch).
	Branch string
	// WALDir is the directory for the Båge write-ahead log.
	WALDir string
}

// editSeam is the function the edit subcommand calls after flag parsing. It
// receives the resolved config + flags and drives the dual-write.
// Production wiring calls runEdit; tests substitute a stub.
type editSeam func(ctx context.Context, cfg config.Config, p editParams) error

// singleFileReIngester satisfies gdd.reIngester by re-ingesting the parent
// directory of a changed file through an ingest.Runner. For the MVP this is a
// full-directory re-ingest; it is the concrete adapter the coordinator uses to
// converge the graph to the committed bytes.
//
// Re-ingesting the parent directory rather than a single file is consistent
// with the coordinator's MVP full-file strategy (coordinator.go §: "FULL-FILE
// re-ingest") — the Runner walks source files in the directory and updates the
// graph for each, including the committed file. Future incremental re-ingest
// (SPEC §8) will swap in a file-scoped adapter here without touching the
// coordinator.
type singleFileReIngester struct {
	runner     *ingest.Runner
	artifactID string
	branch     string
	version    int64
}

// Reingest re-ingests the parent directory of path so the graph reflects the
// post-edit bytes of the changed file.
func (s *singleFileReIngester) Reingest(ctx context.Context, path string) error {
	dir := filepath.Dir(path)
	ref := core.ArtifactRef{ArtifactID: s.artifactID, Branch: s.branch}
	if err := s.runner.Ingest(ctx, dir, ref, s.version); err != nil {
		return fmt.Errorf("re-ingest %q after edit: %w", path, err)
	}
	return nil
}

// runEdit is the production editSeam. It constructs the Båge editor (over a
// temp or caller-supplied WAL directory), the DGraph adapter, and the ingest
// Runner; wires them into a gdd.Coordinator; resolves the target region from
// the flags; and calls Apply. Both the editor and the storage adapter are
// closed before return so the subcommand never leaks resources.
func runEdit(ctx context.Context, cfg config.Config, p editParams) error {
	// Resolve the WAL directory: if the caller did not supply one, use a
	// process-scoped temp directory. The WAL is short-lived (Prepare + Commit
	// run in the same invocation) so OS-managed cleanup is fine.
	walDir := p.WALDir
	if walDir == "" {
		d, err := os.MkdirTemp("", "hylla-edit-wal-*")
		if err != nil {
			return fmt.Errorf("create WAL directory: %w", err)
		}
		defer func() { _ = os.RemoveAll(d) }()
		walDir = d
	}

	// Open the Båge editor (Lang=LangUnknown so the language is auto-detected
	// per file extension, consistent with a mixed-language repository).
	editor, err := bagelib.Open(bagelib.Config{
		Lang:   bagelib.LangUnknown,
		WALDir: walDir,
	})
	if err != nil {
		return fmt.Errorf("open bage editor: %w", err)
	}
	defer func() { _ = editor.Close() }()

	// Build the DGraph storage adapter.
	adapter, err := dgraph.NewAdapter(ctx, dgraph.Config{
		Endpoint:       cfg.DGraph.Endpoint,
		PoolSize:       cfg.DGraph.PoolSize,
		ConnectTimeout: cfg.DGraph.ConnectTimeout,
	})
	if err != nil {
		return fmt.Errorf("build storage adapter: %w", err)
	}
	defer func() { _ = adapter.Close() }()

	// Build the lossless doc-loader chain (shared with the ingest command) so a
	// re-ingest triggered by an edit also routes any binary documents (.pdf) in
	// the changed file's directory through the loader path. Wired via
	// WithDocLoader; code re-ingest behavior is unchanged.
	loader, err := newPDFDocLoader(blobStoreDir)
	if err != nil {
		return fmt.Errorf("build doc loader: %w", err)
	}
	defer func() { _ = loader.Close() }()

	// Build the ingest Runner and wire a singleFileReIngester so the
	// coordinator can re-project the changed file into the graph.
	runner := ingest.NewRunner(bage.NewParser(), adapter, ingest.WithDocLoader(loader))
	ri := &singleFileReIngester{
		runner:     runner,
		artifactID: p.ArtifactID,
		branch:     p.Branch,
		version:    time.Now().UTC().Unix(),
	}

	coord := gdd.NewCoordinator(editor, ri)
	return applyEdit(ctx, coord, p)
}

// ErrLineOutOfRange is returned by applyEdit when --line exceeds the number of
// lines in the target file. Callers can branch on this sentinel via errors.Is.
var ErrLineOutOfRange = errors.New("line out of range")

// applyEdit builds a GraphEdit from p, calls coord.Apply, and returns any
// error. It is split from runEdit so the coordinator-facing logic is testable
// with a stub coordinator.
func applyEdit(ctx context.Context, coord editCoordinator, p editParams) error {
	// Read the live file bytes to resolve the region from the line number.
	src, err := os.ReadFile(p.FilePath)
	if err != nil {
		return fmt.Errorf("read target file %q: %w", p.FilePath, err)
	}

	// Count lines and reject out-of-bounds requests before bage can silently
	// clamp them to EOF. An empty file has 0 lines; any --line value is
	// therefore out of range. Files ending with '\n' use the newline count
	// directly; files without a trailing newline add 1 for the final fragment.
	lineCount := 0
	if len(src) > 0 {
		lineCount = bytes.Count(src, []byte("\n"))
		if src[len(src)-1] != '\n' {
			lineCount++
		}
	}
	if p.Line > lineCount {
		return fmt.Errorf(
			"edit: line %d out of range: file %q has %d lines: %w",
			p.Line, p.FilePath, lineCount, ErrLineOutOfRange,
		)
	}

	reg, err := bagelib.ResolveRange(src, p.Line, "", -1, -1)
	if err != nil {
		return fmt.Errorf("resolve line %d in %q: %w", p.Line, p.FilePath, err)
	}
	// Region.Path must carry the file path so Båge's per-file lock and
	// resolve-under-lock can read the live bytes at Commit time.
	reg.Path = p.FilePath

	graphEdit := gdd.GraphEdit{
		Path:  p.FilePath,
		Edits: []bagelib.Edit{{Region: reg, NewText: p.NewText}},
	}

	if _, err := coord.Apply(ctx, graphEdit); err != nil {
		return classifyEditErr(err, p.FilePath, p.Line)
	}
	return nil
}

// classifyEditErr translates coordinator-level sentinel errors (ErrDrift,
// ErrConflict) into user-friendly messages that surface the failure kind
// clearly, while preserving the underlying cause as %w so callers can
// errors.Is-branch if needed.
func classifyEditErr(err error, filePath string, line int) error {
	switch {
	case errors.Is(err, gdd.ErrDrift):
		return fmt.Errorf(
			"graph/file drift on %q line %d — the file changed between read and commit "+
				"(re-run to re-ground): %w",
			filePath, line, err,
		)
	case errors.Is(err, gdd.ErrConflict):
		return fmt.Errorf(
			"edit conflict on %q line %d — the region was ambiguous or absent "+
				"(re-read the file and retry): %w",
			filePath, line, err,
		)
	default:
		return fmt.Errorf("edit failed: %w", err)
	}
}

// newEditCmd builds `hylla edit` — the graph-driven-development dual-write
// entry point. It loads the layered config, resolves the target region from
// flags, and applies the edit to both the file and the graph via the
// production runEdit seam.
//
// The command applies a single region-anchored line replacement: it reads the
// target file, resolves the specified line, replaces it with --new-text, and
// re-ingests the file into the graph so the projection stays converged with the
// working-tree source of truth.
//
// Flags:
//
//	--file <path>      working-tree file to edit (required)
//	--line <n>         1-based line to replace (required)
//	--new-text <text>  replacement text (required)
//	--artifact <id>    artifact scope for re-ingest (required)
//	--branch <branch>  branch scope for re-ingest (optional)
//	--wal-dir <dir>    Båge WAL directory (optional; defaults to a temp dir)
//	--config <path>    hylla config TOML (optional; defaults to the standard path)
func newEditCmd(out io.Writer) *cobra.Command {
	return newEditCmdWith(out, runEdit)
}

// newEditCmdWith is the testable constructor: identical to newEditCmd but with
// the edit seam injected. Tests pass a stub to assert wiring (flag parsing,
// config load, seam invocation, error surfacing) without a live DGraph or an
// on-disk Båge session.
func newEditCmdWith(out io.Writer, run editSeam) *cobra.Command {
	var (
		filePath   string
		line       int
		newText    string
		artifactID string
		branch     string
		walDir     string
		cfgPath    string
	)

	cmd := &cobra.Command{
		Use:   "edit",
		Short: "Apply a region-anchored edit to a file and re-ingest it into the graph",
		Long: "Edit a single line of a working-tree file and re-ingest it into " +
			"Hylla's graph so the structural projection stays converged with the " +
			"source of truth (FILE-FIRST dual-write via the GDD coordinator). " +
			"The file is updated atomically by Båge; on any failure the file is " +
			"left in its pre-edit state. Drift or conflict errors are surfaced " +
			"with actionable recovery hints.",
		Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			if filePath == "" {
				return fmt.Errorf("--file is required and must be non-empty")
			}
			if line < 1 {
				return fmt.Errorf("--line must be >= 1 (got %d)", line)
			}
			if newText == "" {
				return fmt.Errorf("--new-text is required and must be non-empty")
			}
			if artifactID == "" {
				return fmt.Errorf("--artifact is required and must be non-empty")
			}

			cfg, err := config.Load(cfgPath)
			if err != nil {
				return fmt.Errorf("load config: %w", err)
			}

			p := editParams{
				FilePath:   filePath,
				Line:       line,
				NewText:    newText,
				ArtifactID: artifactID,
				Branch:     branch,
				WALDir:     walDir,
			}

			pr := newPrinter(out)
			if nerr := pr.Notice(laslig.Notice{
				Level: laslig.NoticeInfoLevel,
				Title: "editing",
				Body:  fmt.Sprintf("%s line %d", filePath, line),
			}); nerr != nil {
				return fmt.Errorf("render notice: %w", nerr)
			}

			if err := run(cmd.Context(), cfg, p); err != nil {
				return err
			}

			return pr.Notice(laslig.Notice{
				Level: laslig.NoticeSuccessLevel,
				Title: "edit complete",
				Body:  fmt.Sprintf("%s line %d → re-ingested under %s", filePath, line, artifactID),
			})
		},
	}

	cmd.Flags().StringVar(&filePath, "file", "", "working-tree file to edit (required)")
	cmd.Flags().IntVar(&line, "line", -1, "1-based line number to replace (required)")
	cmd.Flags().StringVar(&newText, "new-text", "", "replacement text for the targeted line (required)")
	cmd.Flags().StringVar(&artifactID, "artifact", "", "artifact id for re-ingest scope (required)")
	cmd.Flags().StringVar(&branch, "branch", "", "branch scope for re-ingest (empty = default branch)")
	cmd.Flags().StringVar(&walDir, "wal-dir", "", "Båge write-ahead log directory (default: temp dir)")
	cmd.Flags().StringVar(&cfgPath, "config", config.DefaultPath, "path to the hylla config TOML")

	return cmd
}
