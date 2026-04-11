// Package enrichment provides helper tests for internal utilities.
package enrichment

import (
	"context"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// TestEnsureLogger_NoOp verifies the no-op logger does not panic.
func TestEnsureLogger_NoOp(t *testing.T) {
	t.Parallel()
	logger := ensureLogger(nil)
	if logger == nil {
		t.Fatalf("expected logger")
	}
	logger.Debug("debug")
	logger.Info("info")
	logger.Warn("warn")
	logger.Error("error")
	logger.With("key", "value")
	logger.SetLevel(ports.LogLevelInfo)
	logger.SetReportTimestamp(true)
	logger.SetReportCaller(true)
	logger.SetTimeFormat(time.RFC3339)
	logger.SetPrefix("prefix")
}

// TestHelperFunctions_MapKeys verifies map helpers return sorted keys.
func TestHelperFunctions_MapKeys(t *testing.T) {
	t.Parallel()
	set := map[string]struct{}{"b": {}, "a": {}, "": {}}
	keys := mapKeys(set)
	if len(keys) != 3 {
		t.Fatalf("expected 3 keys, got %d", len(keys))
	}
	if keys[0] != "" || keys[1] != "a" || keys[2] != "b" {
		t.Fatalf("unexpected key order: %v", keys)
	}
	sorted := mapKeysSorted(set)
	if len(sorted) != 3 {
		t.Fatalf("expected 3 keys, got %d", len(sorted))
	}
	if sorted[1] != "a" || sorted[2] != "b" {
		t.Fatalf("unexpected sorted keys: %v", sorted)
	}
	unique := uniqueSorted([]string{"b", "a", "b", "", "a"})
	if strings.Join(unique, ",") != "a,b" {
		t.Fatalf("unexpected unique values: %v", unique)
	}
}

// TestHelperFunctions_RetryDelay verifies exponential backoff math.
func TestHelperFunctions_RetryDelay(t *testing.T) {
	t.Parallel()
	base := 100 * time.Millisecond
	max := 400 * time.Millisecond
	if retryDelay(1, base, max) != 0 {
		t.Fatalf("expected zero delay on attempt 1")
	}
	if retryDelay(2, base, max) != base {
		t.Fatalf("expected base delay on attempt 2")
	}
	if retryDelay(3, base, max) != 2*base {
		t.Fatalf("expected doubled delay on attempt 3")
	}
	if retryDelay(10, base, max) != max {
		t.Fatalf("expected max delay on high attempt")
	}
}

// TestHelperFunctions_SleepWithContext verifies cancelation handling.
func TestHelperFunctions_SleepWithContext(t *testing.T) {
	t.Parallel()
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if err := sleepWithContext(ctx, 10*time.Millisecond); err == nil {
		t.Fatalf("expected context error")
	}
	if err := sleepWithContext(context.Background(), 0); err != nil {
		t.Fatalf("expected no error on zero delay")
	}
}

// TestImportantCommentTypes verifies comment types are deduplicated.
func TestImportantCommentTypes(t *testing.T) {
	t.Parallel()
	comments := []core.ImportantComment{
		{Type: core.ImportantCommentTodo, Text: "a"},
		{Type: core.ImportantCommentTodo, Text: "b"},
		{Type: "", Text: "c"},
	}
	types := importantCommentTypes(comments)
	if len(types) != 1 || types[0] != string(core.ImportantCommentTodo) {
		t.Fatalf("unexpected comment types: %v", types)
	}
}

// TestBuildContextMap verifies summaries are pulled from completed or external maps.
func TestBuildContextMap(t *testing.T) {
	t.Parallel()
	context := buildContextMap([]string{"a", "b", "c"}, map[string]string{"a": "done"}, map[string]string{"b": "ext"})
	if context["a"] != "done" {
		t.Fatalf("expected completed summary")
	}
	if context["b"] != "ext" {
		t.Fatalf("expected external summary")
	}
	if _, ok := context["c"]; !ok {
		t.Fatalf("expected missing context key")
	}
}

// TestGroupDocstrings verifies docstring formatting for grouped blocks.
func TestGroupDocstrings(t *testing.T) {
	t.Parallel()
	doc := groupDocstrings([]core.EnrichmentInput{
		{ID: "a", Docstring: "First"},
		{ID: "b", Docstring: ""},
	})
	if !strings.Contains(doc, "ID: a") {
		t.Fatalf("expected ID prefix in docstring")
	}
	if !strings.Contains(doc, "First") {
		t.Fatalf("expected docstring content")
	}
}

// TestResolveGroupBlockKind verifies generic kind selection.
func TestResolveGroupBlockKind(t *testing.T) {
	t.Parallel()
	kind := resolveGroupBlockKind([]core.EnrichmentInput{
		{BlockKind: core.BlockKindFunc},
		{BlockKind: core.BlockKindMethod},
	})
	if kind != core.BlockKindGenericFunc {
		t.Fatalf("expected generic func, got %s", kind)
	}
	kind = resolveGroupBlockKind([]core.EnrichmentInput{
		{BlockKind: core.BlockKindStruct},
		{BlockKind: core.BlockKindInterface},
	})
	if kind != core.BlockKindGenericType {
		t.Fatalf("expected generic type, got %s", kind)
	}
}

// TestShouldCopyForward verifies digest checks when prior tasks are available.
func TestShouldCopyForward(t *testing.T) {
	t.Parallel()
	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	ledger := &stubLedger{
		latest:   core.IngestTask{InputDigest: "digest"},
		latestOk: true,
	}
	service := newUnitService(t, &stubStorage{}, ledger)
	tasks := map[string]core.IngestTask{
		"block": {ArtifactRef: ref, TargetID: "block", VersionStart: 1},
	}
	ok, err := service.shouldCopyForward(context.Background(), []string{"block"}, &runTaskState{tasks: tasks}, "digest", 1)
	if err != nil {
		t.Fatalf("should copy forward: %v", err)
	}
	if !ok {
		t.Fatalf("expected copy forward to be true")
	}
}

// TestLoadExternalSummaries verifies external summaries are loaded only for selected summary-context IDs.
func TestLoadExternalSummaries(t *testing.T) {
	t.Parallel()
	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	storage := &stubStorage{
		snapshots: map[string]core.EnrichmentSnapshot{
			"selected": {Summary: "external"},
			"raw":      {Summary: "should stay filtered"},
		},
	}
	service := newUnitService(t, storage, &stubLedger{})
	workItems := map[string]*workItem{
		"w1": {
			NodeType:                 core.EnrichmentNodeBlock,
			SummaryContextIDs:        []string{"selected"},
			ChildContextIDs:          nil,
			CandidateChildContextIDs: []string{"raw"},
		},
	}
	external, err := service.loadExternalSummaries(context.Background(), ref, 1, workItems, map[string]struct{}{}, map[string]struct{}{})
	if err != nil {
		t.Fatalf("load external summaries: %v", err)
	}
	if external["selected"] != "external" {
		t.Fatalf("expected selected external summary, got %v", external)
	}
	if _, ok := external["raw"]; ok {
		t.Fatalf("expected raw unselected context to stay filtered, got %v", external)
	}
}
