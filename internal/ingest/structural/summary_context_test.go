// Package structural verifies structural summary-context selection behavior.
package structural

import (
	"reflect"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// TestAssignSummaryContextMetadata_PackageFiltersChildrenAndPackageDeps verifies package context honors visibility and test eligibility.
func TestAssignSummaryContextMetadata_PackageFiltersChildrenAndPackageDeps(t *testing.T) {
	t.Parallel()

	projects := map[string]core.Project{
		"project:example.com/mod": {
			ID:          "project:example.com/mod",
			ContainsIDs: []string{"example.com/mod/pkg"},
		},
	}
	packages := map[string]core.Package{
		"example.com/mod/pkg": {
			ID:          "example.com/mod/pkg",
			ParentID:    "project:example.com/mod",
			ContainsIDs: []string{"example.com/mod/pkg/Public", "example.com/mod/pkg/privateHelper", "example.com/mod/pkg/TestPublic"},
			DepsPackage: []string{"example.com/mod/internal/support", "example.com/mod/pkg_test", "example.com/ext/pkg"},
		},
		"example.com/mod/internal/support": {
			ID:       "example.com/mod/internal/support",
			Internal: true,
		},
		"example.com/mod/pkg_test": {
			ID:     "example.com/mod/pkg_test",
			IsTest: true,
		},
	}
	blocks := map[string]core.Block{
		"example.com/mod/pkg/Public": {
			ID:         "example.com/mod/pkg/Public",
			Visibility: core.VisibilityPublic,
		},
		"example.com/mod/pkg/privateHelper": {
			ID:         "example.com/mod/pkg/privateHelper",
			Visibility: core.VisibilityPrivate,
		},
		"example.com/mod/pkg/TestPublic": {
			ID:         "example.com/mod/pkg/TestPublic",
			Visibility: core.VisibilityPublic,
			IsTest:     true,
		},
	}

	assignSummaryContextMetadata(projects, packages, blocks)

	gotProject := projects["project:example.com/mod"]
	if !reflect.DeepEqual(gotProject.SummaryContextIDs, []string{"example.com/mod/pkg"}) {
		t.Fatalf("project summary_context_ids = %v, want [example.com/mod/pkg]", gotProject.SummaryContextIDs)
	}

	got := packages["example.com/mod/pkg"]
	if !reflect.DeepEqual(got.SummaryChildContextIDs, []string{"example.com/mod/pkg/Public"}) {
		t.Fatalf("package child context = %v, want [example.com/mod/pkg/Public]", got.SummaryChildContextIDs)
	}
	if !reflect.DeepEqual(got.SummaryDepPackageIDs, []string{"example.com/ext/pkg"}) {
		t.Fatalf("package dep context = %v, want [example.com/ext/pkg]", got.SummaryDepPackageIDs)
	}
	if !reflect.DeepEqual(got.SummaryContextIDs, []string{"example.com/ext/pkg", "example.com/mod/pkg/Public"}) {
		t.Fatalf("package merged context = %v, want [example.com/ext/pkg example.com/mod/pkg/Public]", got.SummaryContextIDs)
	}
}

// TestAssignSummaryContextMetadata_InternalAndTestPackagesKeepEligibleContext verifies internal/test package summaries keep matching private/test context.
func TestAssignSummaryContextMetadata_InternalAndTestPackagesKeepEligibleContext(t *testing.T) {
	t.Parallel()

	packages := map[string]core.Package{
		"example.com/mod/internal/pkg": {
			ID:          "example.com/mod/internal/pkg",
			Internal:    true,
			ContainsIDs: []string{"example.com/mod/internal/pkg/Public", "example.com/mod/internal/pkg/privateHelper"},
			DepsPackage: []string{"example.com/mod/internal/support"},
		},
		"example.com/mod/internal/support": {
			ID:       "example.com/mod/internal/support",
			Internal: true,
		},
		"example.com/mod/pkg_test": {
			ID:          "example.com/mod/pkg_test",
			IsTest:      true,
			ContainsIDs: []string{"example.com/mod/pkg_test/TestPublic"},
			DepsPackage: []string{"example.com/mod/pkg_test_helpers"},
		},
		"example.com/mod/pkg_test_helpers": {
			ID:     "example.com/mod/pkg_test_helpers",
			IsTest: true,
		},
	}
	blocks := map[string]core.Block{
		"example.com/mod/internal/pkg/Public": {
			ID:         "example.com/mod/internal/pkg/Public",
			Visibility: core.VisibilityPublic,
		},
		"example.com/mod/internal/pkg/privateHelper": {
			ID:         "example.com/mod/internal/pkg/privateHelper",
			Visibility: core.VisibilityPrivate,
		},
		"example.com/mod/pkg_test/TestPublic": {
			ID:         "example.com/mod/pkg_test/TestPublic",
			Visibility: core.VisibilityPublic,
			IsTest:     true,
		},
	}

	assignSummaryContextMetadata(nil, packages, blocks)

	internalPkg := packages["example.com/mod/internal/pkg"]
	if !reflect.DeepEqual(internalPkg.SummaryChildContextIDs, []string{"example.com/mod/internal/pkg/Public", "example.com/mod/internal/pkg/privateHelper"}) {
		t.Fatalf("internal package child context = %v, want public+private children", internalPkg.SummaryChildContextIDs)
	}
	if !reflect.DeepEqual(internalPkg.SummaryDepPackageIDs, []string{"example.com/mod/internal/support"}) {
		t.Fatalf("internal package dep context = %v, want internal dep", internalPkg.SummaryDepPackageIDs)
	}

	testPkg := packages["example.com/mod/pkg_test"]
	if !reflect.DeepEqual(testPkg.SummaryChildContextIDs, []string{"example.com/mod/pkg_test/TestPublic"}) {
		t.Fatalf("test package child context = %v, want test child", testPkg.SummaryChildContextIDs)
	}
	if !reflect.DeepEqual(testPkg.SummaryDepPackageIDs, []string{"example.com/mod/pkg_test_helpers"}) {
		t.Fatalf("test package dep context = %v, want test dep", testPkg.SummaryDepPackageIDs)
	}
}

// TestAssignSummaryContextMetadata_BlockKeepsMergedContextInternalOnly verifies block merged context stays on internal node IDs while external deps stay split.
func TestAssignSummaryContextMetadata_BlockKeepsMergedContextInternalOnly(t *testing.T) {
	t.Parallel()

	blocks := map[string]core.Block{
		"example.com/mod/pkg/Thing": {
			ID:             "example.com/mod/pkg/Thing",
			ParentID:       "example.com/mod/pkg",
			Kind:           core.BlockKindStruct,
			SCCID:          "group-1",
			ContainsIDs:    []string{"example.com/mod/pkg/Thing.Do"},
			DepsStdlib:     []string{"fmt"},
			DepsThirdParty: []string{"github.com/acme/self"},
		},
		"example.com/mod/pkg/Thing.Do": {
			ID:             "example.com/mod/pkg/Thing.Do",
			ParentID:       "example.com/mod/pkg/Thing",
			Kind:           core.BlockKindMethod,
			SCCID:          "group-1",
			DepsProject:    []string{"example.com/mod/pkg/Thing", "example.com/mod/pkg/Dep", "example.com/mod/pkg/Mid", "example.com/mod/pkg/TestOnly"},
			DepsThirdParty: []string{"github.com/acme/client"},
		},
		"example.com/mod/pkg/Dep": {
			ID:             "example.com/mod/pkg/Dep",
			ParentID:       "example.com/mod/pkg",
			Kind:           core.BlockKindFunc,
			SCCID:          "group-2",
			DepsStdlib:     []string{"context"},
			DepsThirdParty: []string{"github.com/acme/lib"},
		},
		"example.com/mod/pkg/Mid": {
			ID:          "example.com/mod/pkg/Mid",
			ParentID:    "example.com/mod/pkg",
			Kind:        core.BlockKindFunc,
			SCCID:       "group-3",
			DepsProject: []string{"example.com/mod/pkg/Thing"},
		},
		"example.com/mod/pkg/TestOnly": {
			ID:         "example.com/mod/pkg/TestOnly",
			ParentID:   "example.com/mod/pkg",
			Kind:       core.BlockKindFunc,
			SCCID:      "group-4",
			IsTest:     true,
			DepsStdlib: []string{"testing"},
		},
	}

	assignSummaryContextMetadata(nil, nil, blocks)

	for _, id := range []string{"example.com/mod/pkg/Thing", "example.com/mod/pkg/Thing.Do"} {
		got := blocks[id]
		if !reflect.DeepEqual(got.SummaryChildContextIDs, []string(nil)) {
			t.Fatalf("%s child context = %v, want nil", id, got.SummaryChildContextIDs)
		}
		if !reflect.DeepEqual(got.SummaryDepProjectIDs, []string{"example.com/mod/pkg/Dep"}) {
			t.Fatalf("%s dep project context = %v, want [example.com/mod/pkg/Dep]", id, got.SummaryDepProjectIDs)
		}
		if !reflect.DeepEqual(got.SummaryContextIDs, []string{"example.com/mod/pkg/Dep"}) {
			t.Fatalf("%s merged context = %v, want [example.com/mod/pkg/Dep]", id, got.SummaryContextIDs)
		}
		if !reflect.DeepEqual(got.SummaryDepStdlibIDs, []string{"context", "fmt"}) {
			t.Fatalf("%s stdlib split = %v, want [context fmt]", id, got.SummaryDepStdlibIDs)
		}
		if !reflect.DeepEqual(got.SummaryDepThirdPartyIDs, []string{"github.com/acme/client", "github.com/acme/lib", "github.com/acme/self"}) {
			t.Fatalf("%s third-party split = %v, want [github.com/acme/client github.com/acme/lib github.com/acme/self]", id, got.SummaryDepThirdPartyIDs)
		}
	}
}

// TestLogSummaryContextSelections_EmitsCandidateAndSelectedCounts verifies structural logging exposes the cheap-proof counts before enrichment.
func TestLogSummaryContextSelections_EmitsCandidateAndSelectedCounts(t *testing.T) {
	t.Parallel()

	logger := &recordingLogger{}
	projects := map[string]core.Project{
		"project:example.com/mod": {
			ID:                     "project:example.com/mod",
			ContainsIDs:            []string{"example.com/mod/pkg"},
			SummaryContextIDs:      []string{"example.com/mod/pkg"},
			SummaryChildContextIDs: []string{"example.com/mod/pkg"},
		},
	}
	packages := map[string]core.Package{
		"example.com/mod/pkg": {
			ID:                     "example.com/mod/pkg",
			ContainsIDs:            []string{"example.com/mod/pkg/Public", "example.com/mod/pkg/TestOnly"},
			DepsPackage:            []string{"example.com/ext/pkg"},
			SummaryContextIDs:      []string{"example.com/ext/pkg", "example.com/mod/pkg/Public"},
			SummaryChildContextIDs: []string{"example.com/mod/pkg/Public"},
			SummaryDepPackageIDs:   []string{"example.com/ext/pkg"},
		},
	}
	blocks := map[string]core.Block{
		"example.com/mod/pkg/Public": {
			ID:                      "example.com/mod/pkg/Public",
			Kind:                    core.BlockKindFunc,
			ContainsIDs:             []string{"example.com/mod/pkg/Public.Helper"},
			DepsProject:             []string{"example.com/mod/pkg/Dep"},
			DepsStdlib:              []string{"fmt", "testing"},
			DepsThirdParty:          []string{"github.com/acme/lib"},
			SummaryContextIDs:       []string{"example.com/mod/pkg/Dep"},
			SummaryDepProjectIDs:    []string{"example.com/mod/pkg/Dep"},
			SummaryDepStdlibIDs:     []string{"fmt"},
			SummaryDepThirdPartyIDs: []string{"github.com/acme/lib"},
		},
	}

	logSummaryContextSelections(logger, core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}, "run-1", projects, packages, blocks)

	entry, ok := logger.find("debug", "structural summary context selected", "node_id", "example.com/mod/pkg")
	if !ok {
		t.Fatalf("missing package structural summary-context log: %#v", logger.entries)
	}
	if got := entry.fields["candidate_child_context_ids"]; got != 2 {
		t.Fatalf("candidate_child_context_ids = %#v, want 2", got)
	}
	if got := entry.fields["candidate_dependency_context_ids"]; got != 1 {
		t.Fatalf("candidate_dependency_context_ids = %#v, want 1", got)
	}
	if got := entry.fields["selected_child_context_ids"]; got != 1 {
		t.Fatalf("selected_child_context_ids = %#v, want 1", got)
	}
	if got := entry.fields["selected_dependency_context_ids"]; got != 1 {
		t.Fatalf("selected_dependency_context_ids = %#v, want 1", got)
	}

	blockEntry, ok := logger.find("debug", "structural summary context selected", "node_id", "example.com/mod/pkg/Public")
	if !ok {
		t.Fatalf("missing block structural summary-context log: %#v", logger.entries)
	}
	if got := blockEntry.fields["candidate_external_doc_stdlib_ids"]; got != 2 {
		t.Fatalf("candidate_external_doc_stdlib_ids = %#v, want 2", got)
	}
	if got := blockEntry.fields["selected_external_doc_stdlib_ids"]; got != 1 {
		t.Fatalf("selected_external_doc_stdlib_ids = %#v, want 1", got)
	}
}

type logEntry struct {
	level  string
	msg    string
	fields map[string]any
}

type recordingLogger struct {
	entries []logEntry
}

func (r *recordingLogger) Debug(msg string, keyvals ...any) {
	r.entries = append(r.entries, logEntry{level: "debug", msg: msg, fields: keyvalsToMap(keyvals)})
}
func (r *recordingLogger) Info(string, ...any)      {}
func (r *recordingLogger) Warn(string, ...any)      {}
func (r *recordingLogger) Error(string, ...any)     {}
func (r *recordingLogger) With(...any) ports.Logger { return r }
func (r *recordingLogger) SetLevel(ports.LogLevel)  {}
func (r *recordingLogger) SetReportTimestamp(bool)  {}
func (r *recordingLogger) SetReportCaller(bool)     {}
func (r *recordingLogger) SetTimeFormat(string)     {}
func (r *recordingLogger) SetPrefix(string)         {}

func (r *recordingLogger) find(level string, msg string, key string, want any) (logEntry, bool) {
	for _, entry := range r.entries {
		if entry.level != level || entry.msg != msg {
			continue
		}
		if entry.fields[key] == want {
			return entry, true
		}
	}
	return logEntry{}, false
}

func keyvalsToMap(keyvals []any) map[string]any {
	fields := make(map[string]any, len(keyvals)/2)
	for i := 0; i+1 < len(keyvals); i += 2 {
		key, ok := keyvals[i].(string)
		if !ok {
			continue
		}
		fields[key] = keyvals[i+1]
	}
	return fields
}
