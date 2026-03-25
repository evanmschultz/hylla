// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"errors"
	"os"
	"strings"
	"testing"

	"github.com/charmbracelet/bubbles/list"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/evanmschultz/hylla/internal/core"
)

// TestDefaultInspectEnrichmentMode verifies the runtime default follows ingest config.
func TestDefaultInspectEnrichmentMode(t *testing.T) {
	t.Parallel()

	service := &stubService{config: core.DefaultConfig()}
	if got := defaultInspectEnrichmentMode(service); got != core.EnrichmentModeEmbeddingsOnly {
		t.Fatalf("defaultInspectEnrichmentMode() = %q, want embeddings_only", got)
	}

	service.config.Ingest.EnrichmentMode = core.EnrichmentModeStructuralOnly
	if got := defaultInspectEnrichmentMode(service); got != core.EnrichmentModeStructuralOnly {
		t.Fatalf("defaultInspectEnrichmentMode() = %q, want structural_only", got)
	}
}

// TestNewInspectScreen_DefaultEnrichmentMode verifies the inspect screen default mode.
func TestNewInspectScreen_DefaultEnrichmentMode(t *testing.T) {
	t.Parallel()

	service := &stubService{config: core.DefaultConfig()}
	screen := newInspectScreen(service).(*inspectScreen)
	if screen.enrichmentMode != core.EnrichmentModeEmbeddingsOnly {
		t.Fatalf("newInspectScreen().enrichmentMode = %q, want embeddings_only", screen.enrichmentMode)
	}

	runtimeScreen := newInspectRuntimeScreen(service, InspectPlan{}).(*inspectScreen)
	if runtimeScreen.enrichmentMode != core.EnrichmentModeEmbeddingsOnly {
		t.Fatalf("newInspectRuntimeScreen().enrichmentMode = %q, want embeddings_only", runtimeScreen.enrichmentMode)
	}
}

// TestInspectBuildPlan_Validation covers basic validation errors.
func TestInspectBuildPlan_Validation(t *testing.T) {
	screen := &inspectScreen{
		service: &stubService{},
		source:  "local",
	}
	if _, err := screen.buildPlan(); err == nil {
		t.Fatalf("expected missing repo dir error")
	}
	screen.source = "github"
	screen.repoURL = ""
	if _, err := screen.buildPlan(); err == nil {
		t.Fatalf("expected missing repo url error")
	}
	screen.repoURL = "https://github.com/charmbracelet/fang.git"
	screen.graphRef = "custom"
	if _, err := screen.buildPlan(); err == nil {
		t.Fatalf("expected missing custom dgraph addr error")
	}
}

// TestInspectBuildPlan_GitHubVersion verifies the GitHub version input is propagated.
func TestInspectBuildPlan_GitHubVersion(t *testing.T) {
	screen := &inspectScreen{
		service:  &stubService{},
		source:   "github",
		repoURL:  "https://github.com/charmbracelet/fang.git",
		branch:   "release/v1",
		version:  "v0.1.0",
		graphRef: "local",
	}
	plan, err := screen.buildPlan()
	if err != nil {
		t.Fatalf("buildPlan: %v", err)
	}
	if plan.Version != "v0.1.0" {
		t.Fatalf("expected version v0.1.0, got %q", plan.Version)
	}
	if plan.Branch != "release/v1" {
		t.Fatalf("expected branch release/v1, got %q", plan.Branch)
	}
}

// TestInspectBuildPlan_GitHubCommit verifies the GitHub commit hash input is propagated.
func TestInspectBuildPlan_GitHubCommit(t *testing.T) {
	screen := &inspectScreen{
		service:    &stubService{},
		source:     "github",
		repoURL:    "https://github.com/charmbracelet/fang.git",
		commitHash: "3b93b3b1",
		graphRef:   "local",
	}
	plan, err := screen.buildPlan()
	if err != nil {
		t.Fatalf("buildPlan: %v", err)
	}
	if plan.Ref != "3b93b3b1" {
		t.Fatalf("expected commit hash in ref, got %q", plan.Ref)
	}
	if plan.Version != "" {
		t.Fatalf("expected empty version, got %q", plan.Version)
	}
}

// TestInspectBuildPlan_GitHubVersionFormat verifies version tags require a leading v.
func TestInspectBuildPlan_GitHubVersionFormat(t *testing.T) {
	screen := &inspectScreen{
		service:  &stubService{},
		source:   "github",
		repoURL:  "https://github.com/charmbracelet/fang.git",
		version:  "0.4.0",
		graphRef: "local",
	}
	if _, err := screen.buildPlan(); err == nil {
		t.Fatalf("expected invalid version format error")
	}
}

// TestInspectBuildPlan_GitHubVersionAndCommit verifies only one selector can be provided.
func TestInspectBuildPlan_GitHubVersionAndCommit(t *testing.T) {
	screen := &inspectScreen{
		service:    &stubService{},
		source:     "github",
		repoURL:    "https://github.com/charmbracelet/fang.git",
		version:    "v0.4.0",
		commitHash: "3b93b3b1",
		graphRef:   "local",
	}
	if _, err := screen.buildPlan(); err == nil {
		t.Fatalf("expected conflict error when version and commit are both set")
	}
}

// TestInspectBuildSourcePlan_GitHubDoesNotRequireGraph verifies source phase can complete before runtime graph choices.
func TestInspectBuildSourcePlan_GitHubDoesNotRequireGraph(t *testing.T) {
	screen := &inspectScreen{
		service: &stubService{},
		source:  "github",
		repoURL: "charmbracelet/fang",
	}
	plan, err := screen.buildSourcePlan()
	if err != nil {
		t.Fatalf("buildSourcePlan: %v", err)
	}
	if plan.SourceURL != "https://github.com/charmbracelet/fang.git" {
		t.Fatalf("repo URL = %q, want canonical clone URL", plan.SourceURL)
	}
	if plan.GraphRef != "" {
		t.Fatalf("expected source plan to omit graph ref, got %q", plan.GraphRef)
	}
}

// TestInspectBuildSourcePlan_GitHubKnownRepoSelection verifies known repo suggestions can populate source plan input.
func TestInspectBuildSourcePlan_GitHubKnownRepoSelection(t *testing.T) {
	screen := &inspectScreen{
		service:        &stubService{},
		source:         "github",
		knownRepoInput: "acme/project",
	}
	plan, err := screen.buildSourcePlan()
	if err != nil {
		t.Fatalf("buildSourcePlan: %v", err)
	}
	if plan.SourceURL != "https://github.com/acme/project.git" {
		t.Fatalf("repo URL = %q, want canonical clone URL", plan.SourceURL)
	}
}

// TestInspectBuildSourcePlan_GitHubKnownModeSelection verifies known mode requires known-repo input.
func TestInspectBuildSourcePlan_GitHubKnownModeSelection(t *testing.T) {
	screen := &inspectScreen{
		service:            &stubService{},
		source:             "github",
		knownRepoInputMode: inspectRepoInputKnown,
		knownRepoInput:     "acme/project",
		knownRepoConfirmed: true,
		repoURL:            "ignored/manual",
	}
	plan, err := screen.buildSourcePlan()
	if err != nil {
		t.Fatalf("buildSourcePlan: %v", err)
	}
	if plan.SourceURL != "https://github.com/acme/project.git" {
		t.Fatalf("repo URL = %q, want canonical clone URL", plan.SourceURL)
	}
}

// TestInspectBuildSourcePlan_GitHubKnownModeRequiresSelection verifies known mode fails without one picker selection.
func TestInspectBuildSourcePlan_GitHubKnownModeRequiresSelection(t *testing.T) {
	screen := &inspectScreen{
		service:            &stubService{},
		source:             "github",
		knownRepoInputMode: inspectRepoInputKnown,
	}
	if _, err := screen.buildSourcePlan(); err == nil {
		t.Fatalf("expected known mode to require selected prior repo")
	}
}

// TestInspectBuildSourcePlan_GitHubKnownModeRequiresConfirmation verifies known mode rejects stale values without explicit picker confirmation.
func TestInspectBuildSourcePlan_GitHubKnownModeRequiresConfirmation(t *testing.T) {
	screen := &inspectScreen{
		service:            &stubService{},
		source:             "github",
		knownRepoInputMode: inspectRepoInputKnown,
		knownRepoInput:     "acme/project",
	}
	if _, err := screen.buildSourcePlan(); err == nil {
		t.Fatalf("expected known mode to require explicit picker confirmation")
	}
}

// TestInspectHandleSourceModeTransitions_KnownModeDoesNotOpenOnHover verifies down-arrow highlight does not open picker.
func TestInspectHandleSourceModeTransitions_KnownModeDoesNotOpenOnHover(t *testing.T) {
	screen := &inspectScreen{
		source:             "github",
		phase:              inspectPhaseSource,
		knownRepoInputMode: inspectRepoInputKnown,
		service: &stubService{
			knownReposFn: func() ([]KnownGitHubRepoOption, error) {
				return []KnownGitHubRepoOption{{Input: "acme/project", Display: "acme/project"}}, nil
			},
		},
	}
	cmd := screen.handleSourceModeTransitions(
		inspectRepoInputManual,
		tea.KeyMsg{Type: tea.KeyDown},
	)
	if cmd != nil {
		t.Fatalf("did not expect picker command on hover")
	}
}

// TestInspectHandleSourceModeTransitions_KnownModeAutoOpensPicker verifies known mode opens the full-screen picker on Enter.
func TestInspectHandleSourceModeTransitions_KnownModeAutoOpensPicker(t *testing.T) {
	screen := &inspectScreen{
		source:             "github",
		phase:              inspectPhaseSource,
		knownRepoInputMode: inspectRepoInputKnown,
		service: &stubService{
			knownReposFn: func() ([]KnownGitHubRepoOption, error) {
				return []KnownGitHubRepoOption{{Input: "acme/project", Display: "acme/project"}}, nil
			},
		},
	}
	cmd := screen.handleSourceModeTransitions(
		inspectRepoInputManual,
		tea.KeyMsg{Type: tea.KeyEnter},
	)
	_ = cmd
	if screen.phase != inspectPhaseKnownRepoPicker {
		t.Fatalf("phase = %v, want known repo picker phase", screen.phase)
	}
}

// TestInspectUpdate_KnownModeEnterTransitionDoesNotPanic verifies Enter-triggered picker transition returns before source-form completion checks.
func TestInspectUpdate_KnownModeEnterTransitionDoesNotPanic(t *testing.T) {
	screen := &inspectScreen{
		source:             "github",
		phase:              inspectPhaseSource,
		knownRepoInputMode: inspectRepoInputKnown,
		service: &stubService{
			knownReposFn: func() ([]KnownGitHubRepoOption, error) {
				return []KnownGitHubRepoOption{{Input: "acme/project", Display: "acme/project"}}, nil
			},
		},
	}
	screen.buildForm()
	defer func() {
		if recovered := recover(); recovered != nil {
			t.Fatalf("Update panicked during known picker transition: %v", recovered)
		}
	}()
	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	_ = cmd
	if screen.phase != inspectPhaseKnownRepoPicker {
		t.Fatalf("phase = %v, want known repo picker phase", screen.phase)
	}
}

// TestInspectHandleSourceModeTransitions_KnownModeEnterAfterHoverOpensPicker verifies Enter opens picker after a prior hover-only mode change.
func TestInspectHandleSourceModeTransitions_KnownModeEnterAfterHoverOpensPicker(t *testing.T) {
	screen := &inspectScreen{
		source:             "github",
		phase:              inspectPhaseSource,
		knownRepoInputMode: inspectRepoInputKnown,
		knownRepoInput:     "acme/project",
		service: &stubService{
			knownReposFn: func() ([]KnownGitHubRepoOption, error) {
				return []KnownGitHubRepoOption{{Input: "acme/project", Display: "acme/project"}}, nil
			},
		},
	}
	if cmd := screen.handleSourceModeTransitions(
		inspectRepoInputManual,
		tea.KeyMsg{Type: tea.KeyDown},
	); cmd != nil {
		t.Fatalf("did not expect picker command on hover")
	}
	cmd := screen.handleSourceModeTransitions(
		inspectRepoInputKnown,
		tea.KeyMsg{Type: tea.KeyEnter},
	)
	_ = cmd
	if screen.phase != inspectPhaseKnownRepoPicker {
		t.Fatalf("phase = %v, want known repo picker phase", screen.phase)
	}
}

// TestInspectHandleSourceModeTransitions_KnownModeStaleInvalidSelectionReopensPicker verifies stale non-GitHub confirmation reopens picker on Enter.
func TestInspectHandleSourceModeTransitions_KnownModeStaleInvalidSelectionReopensPicker(t *testing.T) {
	screen := &inspectScreen{
		source:             "github",
		phase:              inspectPhaseSource,
		knownRepoInputMode: inspectRepoInputKnown,
		knownRepoInput:     "charm.land/fang/v2@main",
		knownRepoConfirmed: true,
	}
	cmd := screen.handleSourceModeTransitions(
		inspectRepoInputKnown,
		tea.KeyMsg{Type: tea.KeyEnter},
	)
	_ = cmd
	if screen.phase != inspectPhaseKnownRepoPicker {
		t.Fatalf("phase = %v, want known repo picker phase", screen.phase)
	}
	if screen.knownRepoConfirmed {
		t.Fatalf("expected stale non-github selection to be cleared")
	}
}

// TestInspectHandleKnownRepoPickerSubmit_Selection verifies picker selection hydrates known-repo source input.
func TestInspectHandleKnownRepoPickerSubmit_Selection(t *testing.T) {
	screen := &inspectScreen{
		service:               &stubService{},
		source:                "github",
		phase:                 inspectPhaseKnownRepoPicker,
		knownRepoInputMode:    inspectRepoInputKnown,
		knownRepoPickerChoice: "acme/project",
	}
	_, cmd := screen.handleKnownRepoPickerSubmit()
	if cmd == nil {
		t.Fatalf("expected command to continue flow after picker selection")
	}
	if screen.knownRepoInput != "acme/project" {
		t.Fatalf("known repo input = %q, want %q", screen.knownRepoInput, "acme/project")
	}
	if !screen.knownRepoConfirmed {
		t.Fatalf("expected known repo selection to be confirmed")
	}
	if screen.repoURL != "" {
		t.Fatalf("repoURL = %q, want empty", screen.repoURL)
	}
	if screen.phase != inspectPhaseKnownRepoPicker {
		t.Fatalf("phase = %v, want known picker phase", screen.phase)
	}
}

// TestInspectHandleKnownRepoPickerSubmit_EmptyChoice verifies empty picker selection stays on picker without confirmation.
func TestInspectHandleKnownRepoPickerSubmit_EmptyChoice(t *testing.T) {
	screen := &inspectScreen{
		source:                "github",
		phase:                 inspectPhaseKnownRepoPicker,
		knownRepoInputMode:    inspectRepoInputKnown,
		knownRepoInput:        "",
		knownRepoPickerChoice: inspectKnownRepoEmptyChoice,
	}
	_, cmd := screen.handleKnownRepoPickerSubmit()
	if cmd == nil {
		t.Fatalf("expected form init command")
	}
	if screen.phase != inspectPhaseKnownRepoPicker {
		t.Fatalf("phase = %v, want known picker phase", screen.phase)
	}
	if screen.knownRepoConfirmed {
		t.Fatalf("expected known repo confirmation to remain false")
	}
}

// TestInspectHandleKnownRepoPickerSubmit_UnsupportedChoice verifies unsupported rows stay in picker and do not bounce source flow.
func TestInspectHandleKnownRepoPickerSubmit_UnsupportedChoice(t *testing.T) {
	screen := &inspectScreen{
		source:                "github",
		phase:                 inspectPhaseKnownRepoPicker,
		knownRepoInputMode:    inspectRepoInputKnown,
		knownRepoPickerChoice: "gitlab.com/acme/project",
	}
	_, cmd := screen.handleKnownRepoPickerSubmit()
	if cmd == nil {
		t.Fatalf("expected non-nil command for unsupported picker row feedback")
	}
	if screen.phase != inspectPhaseKnownRepoPicker {
		t.Fatalf("phase = %v, want known picker phase", screen.phase)
	}
	if screen.knownRepoConfirmed {
		t.Fatalf("expected unsupported known repo row to remain unconfirmed")
	}
}

// TestBuildKnownRepoPickerRows_NonGitHubVisibleNonSelectable verifies non-GitHub rows remain visible and marked non-selectable.
func TestBuildKnownRepoPickerRows_NonGitHubVisibleNonSelectable(t *testing.T) {
	rows := buildKnownRepoPickerRows([]KnownGitHubRepoOption{
		{Input: "charm.land/fang/v2", Display: "charm.land/fang/v2"},
		{Input: "charmbracelet/fang", Display: "charmbracelet/fang"},
	})
	if len(rows) != 2 {
		t.Fatalf("rows len = %d, want 2", len(rows))
	}
	if rows[0].value != "charmbracelet/fang" {
		t.Fatalf("row[0] value = %q, want github row first", rows[0].value)
	}
	if rows[1].value != "charm.land/fang/v2" {
		t.Fatalf("row[1] value = %q, want non-github row", rows[1].value)
	}
	if rows[1].selectable {
		t.Fatalf("expected non-github row to be non-selectable")
	}
}

// TestFirstSelectableKnownRepoPickerChoice verifies picker defaults prefer GitHub-selectable rows.
func TestFirstSelectableKnownRepoPickerChoice(t *testing.T) {
	rows := []knownRepoPickerRow{
		{value: "charm.land/fang/v2@main", label: "non-github", selectable: false},
		{value: "charmbracelet/fang", label: "github", selectable: true},
	}
	got := firstSelectableKnownRepoPickerChoice(rows)
	if got != "charmbracelet/fang" {
		t.Fatalf("first selectable = %q, want %q", got, "charmbracelet/fang")
	}
}

// TestKnownRepoPickerFilterRanks_NoMatch verifies custom list filtering returns no matches when query misses.
func TestKnownRepoPickerFilterRanks_NoMatch(t *testing.T) {
	ranks := knownRepoPickerFilterRanks("zzzzzz", []string{"charmbracelet/fang"})
	if len(ranks) != 0 {
		t.Fatalf("rank len = %d, want 0", len(ranks))
	}
}

// TestKnownRepoPickerListHeight verifies list height respects terminal bounds.
func TestKnownRepoPickerListHeight(t *testing.T) {
	if got := knownRepoPickerListHeight(0); got != 12 {
		t.Fatalf("height without screen size = %d, want 12", got)
	}
	if got := knownRepoPickerListHeight(20); got < 3 {
		t.Fatalf("height for small terminal = %d, want at least 3", got)
	}
}

// TestInspectSelectedGitHubRepoInput verifies source-mode input precedence for manual and known modes.
func TestInspectSelectedGitHubRepoInput(t *testing.T) {
	tests := []struct {
		name      string
		mode      string
		repoURL   string
		knownRepo string
		confirmed bool
		want      string
		wantErr   bool
	}{
		{
			name:      "manual uses repo url",
			mode:      inspectRepoInputManual,
			repoURL:   "acme/project",
			knownRepo: "other/repo",
			want:      "acme/project",
		},
		{
			name:      "manual falls back to legacy known repo",
			mode:      inspectRepoInputManual,
			knownRepo: "acme/project",
			want:      "acme/project",
		},
		{
			name:      "known mode requires known repo input",
			mode:      inspectRepoInputKnown,
			knownRepo: "acme/project",
			confirmed: true,
			want:      "acme/project",
		},
		{
			name:      "known mode requires explicit picker confirmation",
			mode:      inspectRepoInputKnown,
			knownRepo: "acme/project",
			wantErr:   true,
		},
		{
			name:    "known mode missing selection errors",
			mode:    inspectRepoInputKnown,
			wantErr: true,
		},
	}
	for _, testCase := range tests {
		screen := &inspectScreen{
			knownRepoInputMode: testCase.mode,
			repoURL:            testCase.repoURL,
			knownRepoInput:     testCase.knownRepo,
			knownRepoConfirmed: testCase.confirmed,
		}
		got, err := screen.selectedGitHubRepoInput()
		if testCase.wantErr {
			if err == nil {
				t.Fatalf("%s: expected error", testCase.name)
			}
			continue
		}
		if err != nil {
			t.Fatalf("%s: selectedGitHubRepoInput: %v", testCase.name, err)
		}
		if got != testCase.want {
			t.Fatalf("%s: selectedGitHubRepoInput = %q, want %q", testCase.name, got, testCase.want)
		}
	}
}

// TestInspectHandleSourceModeTransitions_ManualPrefill verifies switching to manual mode pre-fills repo URL from known selection.
func TestInspectHandleSourceModeTransitions_ManualPrefill(t *testing.T) {
	screen := &inspectScreen{
		source:             "github",
		phase:              inspectPhaseSource,
		knownRepoInputMode: inspectRepoInputManual,
		knownRepoInput:     "acme/project",
	}
	cmd := screen.handleSourceModeTransitions(
		inspectRepoInputKnown,
		tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune{'x'}},
	)
	if cmd != nil {
		t.Fatalf("expected no picker command when switching to manual mode")
	}
	if screen.repoURL != "acme/project" {
		t.Fatalf("repoURL = %q, want %q", screen.repoURL, "acme/project")
	}
}

// TestInspectScreen_HandleBack_RuntimeUsesHistory verifies runtime Esc is handled by app history pop semantics.
func TestInspectScreen_HandleBack_RuntimeUsesHistory(t *testing.T) {
	screen := &inspectScreen{
		phase: inspectPhaseRuntime,
		sourcePlan: InspectPlan{
			SourceURL: "https://github.com/acme/project.git",
			Branch:    "main",
			Version:   "v0.5.0",
		},
	}
	cmd, handled := screen.HandleBack()
	if handled {
		t.Fatalf("expected runtime back to be delegated to app history")
	}
	if cmd != nil {
		t.Fatalf("expected no runtime-specific back command")
	}
}

// TestInspectBeginKnownRepoPicker_Empty verifies full-screen picker still opens when no known repos exist.
func TestInspectBeginKnownRepoPicker_Empty(t *testing.T) {
	screen := &inspectScreen{
		source:             "github",
		phase:              inspectPhaseSource,
		knownRepoInputMode: inspectRepoInputKnown,
		service: &stubService{
			knownReposFn: func() ([]KnownGitHubRepoOption, error) {
				return nil, nil
			},
		},
	}
	cmd := screen.beginKnownRepoPicker()
	_ = cmd
	if screen.phase != inspectPhaseKnownRepoPicker {
		t.Fatalf("phase = %v, want known repo picker phase", screen.phase)
	}
	if screen.form != nil {
		t.Fatalf("expected known repo picker phase to use list state instead of huh form")
	}
}

// TestInspectScreen_HandleBack_KnownPickerFilteringClearsFilter verifies Esc first exits list filtering before leaving picker.
func TestInspectScreen_HandleBack_KnownPickerFilteringClearsFilter(t *testing.T) {
	screen := &inspectScreen{
		phase: inspectPhaseKnownRepoPicker,
	}
	screen.knownRepoPickerRows = buildKnownRepoPickerRows([]KnownGitHubRepoOption{
		{Input: "acme/project", Display: "acme/project"},
	})
	delegate := list.NewDefaultDelegate()
	screen.knownRepoPickerList = list.New(knownRepoPickerListItems(screen.knownRepoPickerRows), delegate, 80, 12)
	screen.knownRepoPickerList.SetShowFilter(true)
	screen.knownRepoPickerList.SetFilteringEnabled(true)
	screen.knownRepoPickerList.SetFilterState(list.Filtering)
	screen.knownRepoPickerList.FilterInput.SetValue("ac")

	cmd, handled := screen.HandleBack()
	if !handled {
		t.Fatalf("expected back handler to consume esc while filtering")
	}
	_ = cmd
	if screen.phase != inspectPhaseKnownRepoPicker {
		t.Fatalf("phase = %v, want known picker phase", screen.phase)
	}
	if screen.knownRepoPickerList.FilterState() != list.Unfiltered {
		t.Fatalf("filter state = %v, want %v", screen.knownRepoPickerList.FilterState(), list.Unfiltered)
	}
	if strings.TrimSpace(screen.knownRepoPickerList.FilterValue()) != "" {
		t.Fatalf("filter value = %q, want empty", screen.knownRepoPickerList.FilterValue())
	}
}

// TestInspectScreen_HandleBack_KnownPickerReturnsToSource verifies Esc exits picker phase when list filtering is inactive.
func TestInspectScreen_HandleBack_KnownPickerReturnsToSource(t *testing.T) {
	screen := &inspectScreen{
		phase:  inspectPhaseKnownRepoPicker,
		source: "github",
	}
	delegate := list.NewDefaultDelegate()
	screen.knownRepoPickerList = list.New([]list.Item{}, delegate, 80, 12)

	cmd, handled := screen.HandleBack()
	if !handled {
		t.Fatalf("expected back handler to consume esc in known picker phase")
	}
	_ = cmd
	if screen.phase != inspectPhaseSource {
		t.Fatalf("phase = %v, want source phase", screen.phase)
	}
	if screen.form == nil {
		t.Fatalf("expected source form after leaving picker phase")
	}
}

// TestInspectUpdateKnownRepoPicker_EnterClearsStaleChoice verifies Enter submit does not reuse stale choice when no row is selected.
func TestInspectUpdateKnownRepoPicker_EnterClearsStaleChoice(t *testing.T) {
	screen := &inspectScreen{
		source:                "github",
		phase:                 inspectPhaseKnownRepoPicker,
		knownRepoInputMode:    inspectRepoInputKnown,
		knownRepoPickerChoice: "acme/project",
	}
	delegate := list.NewDefaultDelegate()
	screen.knownRepoPickerList = list.New([]list.Item{}, delegate, 80, 12)

	_, cmd := screen.updateKnownRepoPicker(tea.KeyMsg{Type: tea.KeyEnter})
	if cmd == nil {
		t.Fatalf("expected non-nil command for empty picker selection feedback")
	}
	if screen.knownRepoPickerChoice != "" {
		t.Fatalf("picker choice = %q, want cleared empty choice", screen.knownRepoPickerChoice)
	}
	if screen.knownRepoConfirmed {
		t.Fatalf("expected stale known repo selection to remain unconfirmed")
	}
}

// TestInspectKnownGitHubRepoOptions verifies known repo suggestions are included in source select options.
func TestInspectKnownGitHubRepoOptions(t *testing.T) {
	screen := &inspectScreen{
		service: &stubService{
			knownReposFn: func() ([]KnownGitHubRepoOption, error) {
				return []KnownGitHubRepoOption{
					{Input: "acme/project", Display: "acme/project"},
					{Input: "acme/project", Display: "duplicate"},
					{Input: "zed/tooling", Display: "zed/tooling"},
				}, nil
			},
		},
	}
	options := screen.knownGitHubRepoOptions()
	if len(options) != 2 {
		t.Fatalf("options len = %d, want 2", len(options))
	}
	if options[0].Input != "acme/project" {
		t.Fatalf("option[0] input = %q, want %q", options[0].Input, "acme/project")
	}
	if options[1].Input != "zed/tooling" {
		t.Fatalf("option[1] input = %q, want %q", options[1].Input, "zed/tooling")
	}
}

// TestInspectBuildRuntimePlan_RequiresGraph verifies runtime phase still enforces graph selection.
func TestInspectBuildRuntimePlan_RequiresGraph(t *testing.T) {
	screen := &inspectScreen{
		service:    &stubService{},
		phase:      inspectPhaseRuntime,
		sourcePlan: InspectPlan{SourceURL: "https://github.com/charmbracelet/fang.git"},
	}
	if _, err := screen.buildRuntimePlan(); err == nil {
		t.Fatalf("expected missing graph error")
	}
}

// TestInspectBuildRuntimePlan_BatchRejectsSpecificRef verifies batch latest-for-all cannot mix with specific refs.
func TestInspectBuildRuntimePlan_BatchRejectsSpecificRef(t *testing.T) {
	screen := &inspectScreen{
		service:  &stubService{},
		phase:    inspectPhaseRuntime,
		graphRef: "local",
		sourcePlan: InspectPlan{
			SourceURL:     "https://github.com/charmbracelet/x.git",
			BatchVersions: []string{"input/v0.3.7", "term/v0.2.2"},
			Version:       "v0.1.0",
		},
	}
	if _, err := screen.buildRuntimePlan(); err == nil {
		t.Fatalf("expected batch/version conflict error")
	}
}

// TestInspectBuildRuntimePlan_AdvancedBranchRequiresReselection verifies branch-only advanced overrides reject stale exact selectors from the earlier picker flow.
func TestInspectBuildRuntimePlan_AdvancedBranchRequiresReselection(t *testing.T) {
	screen := &inspectScreen{
		service:  &stubService{},
		phase:    inspectPhaseRuntime,
		graphRef: "local",
		sourcePlan: InspectPlan{
			SourceURL: "https://github.com/charmbracelet/x.git",
			Branch:    "main",
			Version:   "v0.1.0",
		},
		advanced: true,
		advancedIn: InspectAdvanced{
			Branch: "release/v1",
		},
	}
	if _, err := screen.buildRuntimePlan(); err == nil {
		t.Fatalf("expected stale branch/version reselection error")
	}
}

// TestInspectBuildRuntimePlan_AdvancedSelectorsNormalizeExactSelection verifies explicit advanced selectors clear stale batch and exact-selection state.
func TestInspectBuildRuntimePlan_AdvancedSelectorsNormalizeExactSelection(t *testing.T) {
	screen := &inspectScreen{
		service:  &stubService{},
		phase:    inspectPhaseRuntime,
		graphRef: "local",
		sourcePlan: InspectPlan{
			SourceURL:     "https://github.com/charmbracelet/x.git",
			Branch:        "main",
			Version:       "v0.1.0",
			BatchVersions: []string{"input/v0.3.7", "term/v0.2.2"},
		},
		advanced: true,
		advancedIn: InspectAdvanced{
			Branch:  "release/v1",
			Version: "v1.2.3",
			Commit:  "feedface",
		},
	}
	plan, err := screen.buildRuntimePlan()
	if err != nil {
		t.Fatalf("buildRuntimePlan: %v", err)
	}
	if plan.Branch != "release/v1" {
		t.Fatalf("branch = %q, want %q", plan.Branch, "release/v1")
	}
	if plan.Ref != "feedface" {
		t.Fatalf("ref = %q, want %q", plan.Ref, "feedface")
	}
	if plan.Version != "" {
		t.Fatalf("version = %q, want empty", plan.Version)
	}
	if len(plan.BatchVersions) != 0 {
		t.Fatalf("batch versions = %#v, want cleared", plan.BatchVersions)
	}
}

// TestExpandBatchInspectPlans verifies batch selections become unique single-version plans.
func TestExpandBatchInspectPlans(t *testing.T) {
	plans, err := expandBatchInspectPlans(InspectPlan{
		SourceURL:     "https://github.com/charmbracelet/x.git",
		RunID:         "inspect-123",
		BatchVersions: []string{"input/v0.3.7", "term/v0.2.2", "input/v0.3.7"},
	})
	if err != nil {
		t.Fatalf("expandBatchInspectPlans: %v", err)
	}
	if len(plans) != 2 {
		t.Fatalf("plans len = %d, want 2", len(plans))
	}
	if plans[0].Version != "input/v0.3.7" || plans[1].Version != "term/v0.2.2" {
		t.Fatalf("unexpected batch versions: %#v", plans)
	}
	if plans[0].RunID == plans[1].RunID {
		t.Fatalf("expected unique run ids, got %q", plans[0].RunID)
	}
	if len(plans[0].BatchVersions) != 0 || len(plans[1].BatchVersions) != 0 {
		t.Fatalf("expected expanded plans to clear BatchVersions, got %#v", plans)
	}
}

// TestStartInspectSelection_BatchFocusesParent verifies batch ingest routes focus to the synthetic batch parent process.
func TestStartInspectSelection_BatchFocusesParent(t *testing.T) {
	started := []InspectPlan{}
	service := &stubService{
		startInspectBatchFn: func(plan InspectPlan) (*InspectInstance, error) {
			started = append(started, plan)
			return &InspectInstance{ID: "inspect-batch-1", Title: "Batch ingest charmbracelet/x"}, nil
		},
	}
	cmd := startInspectSelection(service, InspectPlan{
		SourceURL:     "https://github.com/charmbracelet/x.git",
		RunID:         "inspect-123",
		BatchVersions: []string{"input/v0.3.7", "term/v0.2.2"},
	})
	if cmd == nil {
		t.Fatalf("expected workspace selection command")
	}
	msg := cmd()
	selectMsg, ok := msg.(selectWorkspaceProcessMsg)
	if !ok {
		t.Fatalf("expected selectWorkspaceProcessMsg, got %T", msg)
	}
	if selectMsg.Kind != "ingest" {
		t.Fatalf("select kind = %q, want %q", selectMsg.Kind, "ingest")
	}
	if selectMsg.ID != "inspect-batch-1" {
		t.Fatalf("select id = %q, want %q", selectMsg.ID, "inspect-batch-1")
	}
	if len(started) != 1 {
		t.Fatalf("started len = %d, want 1", len(started))
	}
	if len(started[0].BatchVersions) != 2 {
		t.Fatalf("expected batch versions to be preserved, got %#v", started[0])
	}
}

// TestStartInspectSelection_BatchFailureShowsModal verifies batch start failures surface a user-facing modal.
func TestStartInspectSelection_BatchFailureShowsModal(t *testing.T) {
	service := &stubService{
		startInspectBatchFn: func(plan InspectPlan) (*InspectInstance, error) {
			return nil, errors.New("batch ingest failed")
		},
	}
	cmd := startInspectSelection(service, InspectPlan{
		SourceURL:     "https://github.com/charmbracelet/x.git",
		RunID:         "inspect-123",
		BatchVersions: []string{"input/v0.3.7", "term/v0.2.2"},
	})
	if cmd == nil {
		t.Fatalf("expected batch command")
	}
	msg := cmd()
	if _, ok := msg.(openModalMsg); !ok {
		t.Fatalf("expected openModalMsg, got %T", msg)
	}
}

// TestStartInspectSelection_BatchNilInstanceShowsModal verifies nil batch starts are rejected.
func TestStartInspectSelection_BatchNilInstanceShowsModal(t *testing.T) {
	service := &stubService{
		startInspectBatchFn: func(plan InspectPlan) (*InspectInstance, error) {
			return nil, nil
		},
	}
	cmd := startInspectSelection(service, InspectPlan{
		SourceURL:     "https://github.com/charmbracelet/x.git",
		RunID:         "inspect-123",
		BatchVersions: []string{"input/v0.3.7", "term/v0.2.2"},
	})
	if cmd == nil {
		t.Fatalf("expected batch command")
	}
	msg := cmd()
	if _, ok := msg.(openModalMsg); !ok {
		t.Fatalf("expected openModalMsg, got %T", msg)
	}
}

// TestInspectHandleRuntimeSubmit_BatchLatestForAll verifies runtime submit preserves batch selections through plan build and batch start.
func TestInspectHandleRuntimeSubmit_BatchLatestForAll(t *testing.T) {
	started := []InspectPlan{}
	screen := &inspectScreen{
		service: &stubService{startInspectBatchFn: func(plan InspectPlan) (*InspectInstance, error) {
			started = append(started, plan)
			return &InspectInstance{ID: "inspect-batch-1", Title: "Batch ingest charmbracelet/x"}, nil
		}},
		phase:    inspectPhaseRuntime,
		graphRef: "local",
		sourcePlan: InspectPlan{
			SourceURL:     "https://github.com/charmbracelet/x.git",
			BatchVersions: []string{"input/v0.3.7", "term/v0.2.2"},
		},
	}
	_, cmd := screen.handleRuntimeSubmit()
	if cmd == nil {
		t.Fatalf("expected runtime submit command")
	}
	msg := cmd()
	batchMsg, ok := msg.(tea.BatchMsg)
	if !ok {
		t.Fatalf("expected tea.BatchMsg, got %T", msg)
	}
	if len(batchMsg) != 2 {
		t.Fatalf("batch msg len = %d, want 2", len(batchMsg))
	}
	selectMsg, ok := batchMsg[1]().(selectWorkspaceProcessMsg)
	if !ok {
		t.Fatalf("expected final batch message to select workspace process, got %T", batchMsg[1]())
	}
	if selectMsg.Kind != "ingest" {
		t.Fatalf("select kind = %q, want %q", selectMsg.Kind, "ingest")
	}
	if selectMsg.ID != "inspect-batch-1" {
		t.Fatalf("select id = %q, want %q", selectMsg.ID, "inspect-batch-1")
	}
	if len(started) != 1 {
		t.Fatalf("started len = %d, want 1", len(started))
	}
	if started[0].GraphRef != "local" {
		t.Fatalf("expected graph ref to propagate, got %#v", started)
	}
	if len(started[0].BatchVersions) != 2 {
		t.Fatalf("expected batch versions to propagate, got %#v", started)
	}
}

// TestBatchInspectRunID_CollisionSafe verifies colliding sanitized version tags still produce unique child run IDs.
func TestBatchInspectRunID_CollisionSafe(t *testing.T) {
	first := batchInspectRunID("inspect-123", "module/this-tag-name-is-very-long-and-will-be-truncated-before-it-ends-v0.1.0", 0)
	second := batchInspectRunID("inspect-123", "module/this-tag-name-is-very-long-and-will-be-truncated-before-it-ends-v0.2.0", 1)
	if first == second {
		t.Fatalf("expected unique run ids, got %q", first)
	}
	if !strings.HasSuffix(first, "-1") {
		t.Fatalf("first run id = %q, want -1 suffix", first)
	}
	if !strings.HasSuffix(second, "-2") {
		t.Fatalf("second run id = %q, want -2 suffix", second)
	}
}

// TestStartInspectSelection_EmptyBatchSelectionShowsError verifies empty batch selections fail before any ingest starts.
func TestStartInspectSelection_EmptyBatchSelectionShowsError(t *testing.T) {
	cmd := startInspectSelection(&stubService{}, InspectPlan{
		SourceURL:     "https://github.com/charmbracelet/x.git",
		BatchVersions: []string{"", "   "},
	})
	if cmd == nil {
		t.Fatalf("expected error command")
	}
	if _, ok := cmd().(openModalMsg); !ok {
		t.Fatalf("expected openModalMsg, got %T", cmd())
	}
}

// TestInspectModelOverrides verifies model override resolution.
func TestInspectModelOverrides(t *testing.T) {
	screen := &inspectScreen{}
	screen.summaryModelChoice = "custom"
	screen.summaryModelCustom = "gpt-test"
	screen.embeddingModelChoice = "text-embedding-test"
	screen.applyAdvancedModelOverrides()
	if screen.advancedIn.SummaryModel != "gpt-test" {
		t.Fatalf("expected custom summary model, got %q", screen.advancedIn.SummaryModel)
	}
	if screen.advancedIn.EmbeddingModel != "text-embedding-test" {
		t.Fatalf("expected embedding model override, got %q", screen.advancedIn.EmbeddingModel)
	}
}

// TestValidateEnrichmentAuth verifies missing API keys are detected.
func TestValidateEnrichmentAuth(t *testing.T) {
	envName := "HYLLA_TEST_SUMMARY_KEY"
	_ = os.Unsetenv(envName)
	config := core.Config{
		Providers: map[string]core.ProviderConfig{
			"openai": {APIKeyEnv: envName, Type: "openai"},
		},
		Enrichment: core.EnrichmentConfig{ProviderRef: "openai"},
		Embedding:  core.EmbeddingConfig{ProviderRef: "openai"},
	}
	screen := &inspectScreen{service: &stubService{config: config}}
	plan := InspectPlan{EnrichmentMode: core.EnrichmentModeFull, Advanced: InspectAdvanced{}}
	if err := screen.validateEnrichmentAuth(plan); err == nil {
		t.Fatalf("expected missing key error")
	}
}

// TestMaybeRebuildForProviderChange verifies model options rebuild on provider change.
func TestMaybeRebuildForProviderChange(t *testing.T) {
	config := core.Config{
		Providers: map[string]core.ProviderConfig{
			"openai": {Type: "openai"},
			"other":  {Type: "openai"},
		},
		Enrichment: core.EnrichmentConfig{ProviderRef: "openai"},
	}
	screen := &inspectScreen{
		service:             &stubService{config: config},
		advanced:            true,
		lastSummaryProvider: "openai",
		advancedIn:          InspectAdvanced{SummaryProvider: "other"},
	}
	cmd := screen.maybeRebuildForProviderChange()
	if cmd == nil {
		t.Fatalf("expected rebuild cmd")
	}
	if screen.lastSummaryProvider != "other" {
		t.Fatalf("expected provider update, got %q", screen.lastSummaryProvider)
	}
}

// TestShouldPromptVersion verifies prompt behavior for requested refs.
func TestShouldPromptVersion(t *testing.T) {
	info := RepoVersionOptions{
		Versioned:     true,
		LatestRelease: "v1.0.0",
	}
	if shouldPromptVersion(info, "main", false) {
		t.Fatalf("expected no prompt for non-version ref")
	}
	if !shouldPromptVersion(info, "", false) {
		t.Fatalf("expected prompt when no ref provided")
	}
	if shouldPromptVersion(info, "v1.0.0", true) {
		t.Fatalf("expected no prompt when version provided")
	}

	info = RepoVersionOptions{Versioned: false}
	if !shouldPromptVersion(info, "", false) {
		t.Fatalf("expected prompt when repo is not versioned and ref missing")
	}
	if shouldPromptVersion(info, "3b93b3b1", false) {
		t.Fatalf("expected no prompt when commit hash provided")
	}
}
