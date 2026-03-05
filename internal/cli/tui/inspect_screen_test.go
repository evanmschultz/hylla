// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"os"
	"testing"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/evanmschultz/hylla/internal/core"
)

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
	if plan.RepoURL != "https://github.com/charmbracelet/fang.git" {
		t.Fatalf("repo URL = %q, want canonical clone URL", plan.RepoURL)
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
	if plan.RepoURL != "https://github.com/acme/project.git" {
		t.Fatalf("repo URL = %q, want canonical clone URL", plan.RepoURL)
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
	if plan.RepoURL != "https://github.com/acme/project.git" {
		t.Fatalf("repo URL = %q, want canonical clone URL", plan.RepoURL)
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
		t.Fatalf("did not expect picker modal command on hover")
	}
}

// TestInspectHandleSourceModeTransitions_KnownModeAutoOpensPicker verifies known mode opens picker on Enter.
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
	if cmd == nil {
		t.Fatalf("expected picker modal command when switching to known mode")
	}
	msg := cmd()
	open, ok := msg.(openModalMsg)
	if !ok || open.modal == nil {
		t.Fatalf("expected openModalMsg with picker modal, got %T", msg)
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
		t.Fatalf("did not expect picker modal command on hover")
	}
	cmd := screen.handleSourceModeTransitions(
		inspectRepoInputKnown,
		tea.KeyMsg{Type: tea.KeyEnter},
	)
	if cmd == nil {
		t.Fatalf("expected picker modal command after enter confirmation")
	}
	msg := cmd()
	open, ok := msg.(openModalMsg)
	if !ok || open.modal == nil {
		t.Fatalf("expected openModalMsg with picker modal, got %T", msg)
	}
}

// TestInspectHandleModalResult_KnownRepoPickerSelection verifies picker selection hydrates known-repo source input.
func TestInspectHandleModalResult_KnownRepoPickerSelection(t *testing.T) {
	screen := &inspectScreen{
		service:            &stubService{},
		source:             "github",
		phase:              inspectPhaseSource,
		knownRepoInputMode: inspectRepoInputKnown,
	}
	handled, cmd := screen.handleModalResult(modalResultMsg{
		ID:        inspectKnownRepoPickerModalID,
		Confirmed: true,
		Choice:    "acme/project",
	})
	if !handled {
		t.Fatalf("expected modal result to be handled")
	}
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
	if _, ok := cmd().(pushScreenMsg); !ok {
		t.Fatalf("expected pushScreenMsg command after picker selection")
	}
}

// TestInspectHandleModalResult_KnownRepoPickerCancel verifies canceling picker preserves existing values.
func TestInspectHandleModalResult_KnownRepoPickerCancel(t *testing.T) {
	screen := &inspectScreen{
		source:             "github",
		phase:              inspectPhaseSource,
		knownRepoInputMode: inspectRepoInputKnown,
		knownRepoInput:     "acme/project",
	}
	handled, cmd := screen.handleModalResult(modalResultMsg{
		ID:        inspectKnownRepoPickerModalID,
		Confirmed: false,
		Choice:    "ignored/repo",
	})
	if !handled {
		t.Fatalf("expected modal result to be handled")
	}
	if cmd != nil {
		t.Fatalf("did not expect form reset command")
	}
	if screen.knownRepoInput != "acme/project" {
		t.Fatalf("known repo input = %q, want unchanged", screen.knownRepoInput)
	}
}

// TestInspectUpdate_PickerModalResult verifies Update routes picker modal results before form updates.
func TestInspectUpdate_PickerModalResult(t *testing.T) {
	screen := &inspectScreen{
		source:             "github",
		phase:              inspectPhaseSource,
		knownRepoInputMode: inspectRepoInputKnown,
	}
	screen.buildForm()
	if screen.form == nil {
		t.Fatalf("expected source form")
	}
	_, cmd := screen.Update(modalResultMsg{
		ID:        inspectKnownRepoPickerModalID,
		Confirmed: true,
		Choice:    "acme/project",
	})
	if cmd != nil {
		t.Fatalf("did not expect reset command after picker result")
	}
	if screen.knownRepoInput != "acme/project" {
		t.Fatalf("known repo input = %q, want %q", screen.knownRepoInput, "acme/project")
	}
	if !screen.knownRepoConfirmed {
		t.Fatalf("expected known repo selection to be confirmed")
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

// TestInspectScreen_HandleBack_RuntimeToSource verifies Esc inside runtime returns to source step.
func TestInspectScreen_HandleBack_RuntimeToSource(t *testing.T) {
	screen := &inspectScreen{
		phase: inspectPhaseRuntime,
		sourcePlan: InspectPlan{
			RepoURL: "https://github.com/acme/project.git",
			Branch:  "main",
			Version: "v0.5.0",
		},
	}
	cmd, handled := screen.HandleBack()
	if !handled {
		t.Fatalf("expected HandleBack to consume runtime back action")
	}
	if cmd == nil {
		t.Fatalf("expected form init command after runtime back")
	}
	if screen.phase != inspectPhaseSource {
		t.Fatalf("phase = %v, want source phase", screen.phase)
	}
	if screen.source != "github" {
		t.Fatalf("source = %q, want github", screen.source)
	}
	if screen.version != "v0.5.0" {
		t.Fatalf("version = %q, want %q", screen.version, "v0.5.0")
	}
}

// TestInspectOpenKnownRepoPicker_Empty verifies picker modal still opens when no known repos exist.
func TestInspectOpenKnownRepoPicker_Empty(t *testing.T) {
	screen := &inspectScreen{
		service: &stubService{
			knownReposFn: func() ([]KnownGitHubRepoOption, error) {
				return nil, nil
			},
		},
	}
	cmd := screen.openKnownRepoPicker()
	if cmd == nil {
		t.Fatalf("expected picker modal command")
	}
	msg := cmd()
	open, ok := msg.(openModalMsg)
	if !ok || open.modal == nil {
		t.Fatalf("expected openModalMsg with picker modal, got %T", msg)
	}
	if len(open.modal.options) != 0 {
		t.Fatalf("expected no options, got %d", len(open.modal.options))
	}
	if !open.modal.filterEnabled {
		t.Fatalf("expected filter-enabled modal")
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
		sourcePlan: InspectPlan{RepoURL: "https://github.com/charmbracelet/fang.git"},
	}
	if _, err := screen.buildRuntimePlan(); err == nil {
		t.Fatalf("expected missing graph error")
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

// TestValidateEnrichAuth verifies missing API keys are detected.
func TestValidateEnrichAuth(t *testing.T) {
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
	plan := InspectPlan{Enrich: true, Advanced: InspectAdvanced{}}
	if err := screen.validateEnrichAuth(plan); err == nil {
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
