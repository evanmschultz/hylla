// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"os"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	updatepkg "github.com/evanmschultz/hylla/internal/update"
)

// updateSourceChoice identifies which source transport should drive one update run.
type updateSourceChoice string

const (
	// updateSourceChoiceAuto keeps the default remote-tracking behavior unless Hylla must ask the operator to choose.
	updateSourceChoiceAuto updateSourceChoice = "auto"
	// updateSourceChoiceRemote forces update execution to follow the tracked remote source.
	updateSourceChoiceRemote updateSourceChoice = "remote"
	// updateSourceChoiceLocal forces update execution to use the supplied local checkout HEAD.
	updateSourceChoiceLocal updateSourceChoice = "local"
)

// updateSourceRelation describes how one local checkout HEAD compares to the tracked remote target.
type updateSourceRelation string

const (
	// updateSourceRelationUnknown reports that Hylla could not compare the local and remote commits safely.
	updateSourceRelationUnknown updateSourceRelation = "unknown"
	// updateSourceRelationSame reports that local HEAD and the tracked remote target resolve to the same commit.
	updateSourceRelationSame updateSourceRelation = "same"
	// updateSourceRelationLocalAhead reports that local HEAD is ahead of the tracked remote target.
	updateSourceRelationLocalAhead updateSourceRelation = "local_ahead"
	// updateSourceRelationRemoteAhead reports that the tracked remote target is ahead of local HEAD.
	updateSourceRelationRemoteAhead updateSourceRelation = "remote_ahead"
	// updateSourceRelationDiverged reports that local HEAD and the tracked remote target diverged.
	updateSourceRelationDiverged updateSourceRelation = "diverged"
)

// updateSourceSelectionOptions captures optional local-source hints and explicit operator choice for update planning.
type updateSourceSelectionOptions struct {
	LocalSourceDir string             // LocalSourceDir points at the candidate local checkout root when available.
	Choice         updateSourceChoice // Choice forces local or remote execution when set; auto keeps default planning behavior.
	Explicit       bool               // Explicit reports whether LocalSourceDir came from direct user intent instead of an implicit cwd hint.
}

// preparedArtifactUpdatePlan captures one backend update plan plus the resolved execution-source decision.
type preparedArtifactUpdatePlan struct {
	Plan   artifactUpdatePlan    // Plan carries the backend dry-run result with any source-choice adjustments applied.
	Source updateSourceSelection // Source records how local-vs-remote execution was resolved.
}

// updateSourceSelection records the resolved execution source for one lineage update.
type updateSourceSelection struct {
	Choice         updateSourceChoice   // Choice identifies whether the update should execute from remote or local state.
	ChoiceRequired bool                 // ChoiceRequired reports whether the operator must choose local or remote before Hylla can proceed.
	Reason         string               // Reason explains the choice or why explicit selection is required.
	LocalSourceDir string               // LocalSourceDir records the candidate local checkout path when one matched the lineage source.
	LocalRepoRoot  string               // LocalRepoRoot records the resolved artifact root used for local execution.
	LocalBranch    string               // LocalBranch records the current branch of the candidate local checkout.
	LocalCommit    string               // LocalCommit records the current HEAD commit of the candidate local checkout.
	RemoteCommit   string               // RemoteCommit records the tracked remote target commit selected by backend planning.
	Relation       updateSourceRelation // Relation reports how LocalCommit compares to RemoteCommit.
	LocalAhead     int                  // LocalAhead reports how many commits local HEAD is ahead when Relation is local_ahead or diverged.
	RemoteAhead    int                  // RemoteAhead reports how many commits the remote target is ahead when Relation is remote_ahead or diverged.
}

// resolveCurrentUpdateSourceDirHint discovers the current checkout root for implicit TUI source-choice hints.
var resolveCurrentUpdateSourceDirHint = func() string {
	repoRoot, err := resolveRepoRoot("")
	if err != nil {
		return ""
	}
	return strings.TrimSpace(repoRoot)
}

// prepareArtifactUpdatePlanWithSource applies optional local-vs-remote source-choice handling to one backend update plan.
func prepareArtifactUpdatePlanWithSource(
	ctx context.Context,
	plan artifactUpdatePlan,
	options updateSourceSelectionOptions,
) (preparedArtifactUpdatePlan, error) {
	prepared := preparedArtifactUpdatePlan{
		Plan: plan,
		Source: updateSourceSelection{
			Choice:       updateSourceChoiceRemote,
			RemoteCommit: strings.TrimSpace(plan.TargetCommit),
			Relation:     updateSourceRelationUnknown,
		},
	}
	if !plan.ActionClass.Actionable() || plan.Err != nil || plan.Policy == nil {
		if plan.Err != nil || plan.Policy == nil {
			return prepared, nil
		}
	}
	if plan.Policy.Mode != core.ArtifactUpdateModeFloatingBranch {
		return prepared, nil
	}
	localSourceDir := strings.TrimSpace(options.LocalSourceDir)
	if localSourceDir == "" {
		return prepared, nil
	}
	if ctx == nil {
		ctx = context.Background()
	}
	localSource, err := resolveRepoSourceForUpdate(repoSourceOptions{
		SourceDir: localSourceDir,
		Ctx:       ctx,
	})
	if err != nil {
		if options.Explicit {
			return prepared, err
		}
		return prepared, nil
	}
	selection, matched, err := evaluateLocalUpdateSource(ctx, plan, localSource, options)
	if err != nil {
		return prepared, err
	}
	if !matched {
		return prepared, nil
	}
	prepared.Source = selection
	switch {
	case selection.ChoiceRequired:
		prepared.Plan.ActionClass = updateActionConfirmRequired
		prepared.Plan.Reason = joinUpdateReasons(prepared.Plan.Reason, selection.Reason)
	case selection.Choice == updateSourceChoiceLocal:
		if !prepared.Plan.ActionClass.Actionable() {
			prepared.Plan.ActionClass = updateActionClassForEnrichmentMode(prepared.Plan.EnrichmentMode)
		}
		prepared.Plan.TargetCommit = strings.TrimSpace(selection.LocalCommit)
		prepared.Plan.Reason = joinUpdateReasons(prepared.Plan.Reason, selection.Reason)
	default:
		prepared.Plan.Reason = joinUpdateReasons(prepared.Plan.Reason, selection.Reason)
	}
	return prepared, nil
}

// updateActionClassForEnrichmentMode derives the expected actionable update class from one stored enrichment mode.
func updateActionClassForEnrichmentMode(mode string) updatepkg.ActionClass {
	switch strings.TrimSpace(mode) {
	case core.EnrichmentModeFull:
		return updatepkg.ActionStructuralEnrichmentUpdate
	case core.EnrichmentModeEmbeddingsOnly:
		return updatepkg.ActionStructuralEmbeddingsUpdate
	default:
		return updatepkg.ActionStructuralUpdate
	}
}

// evaluateLocalUpdateSource compares one matching local checkout against the tracked remote target.
func evaluateLocalUpdateSource(
	ctx context.Context,
	plan artifactUpdatePlan,
	localSource repoSource,
	options updateSourceSelectionOptions,
) (updateSourceSelection, bool, error) {
	selection := updateSourceSelection{
		Choice:         updateSourceChoiceRemote,
		LocalSourceDir: strings.TrimSpace(options.LocalSourceDir),
		LocalRepoRoot:  strings.TrimSpace(localSource.RepoRoot),
		RemoteCommit:   strings.TrimSpace(plan.TargetCommit),
		Relation:       updateSourceRelationUnknown,
	}
	if !updateSourceMatchesLineage(localSource, plan.Metadata) {
		if options.Explicit {
			return selection, false, fmt.Errorf(
				"local source %q does not match stored lineage source for %s",
				strings.TrimSpace(options.LocalSourceDir),
				plan.ArtifactRefString(),
			)
		}
		return selection, false, nil
	}
	localGitRoot := strings.TrimSpace(localSource.SourceRoot)
	if localGitRoot == "" {
		localGitRoot = strings.TrimSpace(localSource.RepoRoot)
	}
	localBranch, localCommit, err := gitMetadata(ctx, localGitRoot)
	if err != nil {
		if options.Explicit {
			return selection, true, fmt.Errorf("resolve local git metadata: %w", err)
		}
		return selection, false, nil
	}
	selection.LocalBranch = strings.TrimSpace(localBranch)
	selection.LocalCommit = strings.TrimSpace(localCommit)
	relation, localAhead, remoteAhead, err := compareUpdateSourceHeads(ctx, localGitRoot, selection.LocalCommit, selection.RemoteCommit)
	if err != nil {
		return selection, true, err
	}
	selection.Relation = relation
	selection.LocalAhead = localAhead
	selection.RemoteAhead = remoteAhead
	switch normalizeUpdateSourceChoice(options.Choice) {
	case updateSourceChoiceLocal:
		selection.Choice = updateSourceChoiceLocal
		selection.Reason = describeUpdateSourceSelection(selection, true)
		return selection, true, nil
	case updateSourceChoiceRemote:
		selection.Choice = updateSourceChoiceRemote
		selection.Reason = describeUpdateSourceSelection(selection, false)
		return selection, true, nil
	}
	switch relation {
	case updateSourceRelationLocalAhead, updateSourceRelationDiverged:
		selection.ChoiceRequired = true
		selection.Reason = describeUpdateSourceConflict(selection)
	case updateSourceRelationSame, updateSourceRelationRemoteAhead:
		selection.Reason = describeUpdateSourceSelection(selection, false)
	default:
		selection.ChoiceRequired = true
		selection.Reason = describeUpdateSourceConflict(selection)
	}
	return selection, true, nil
}

// updateSourceMatchesLineage reports whether one local checkout belongs to the stored lineage source.
func updateSourceMatchesLineage(localSource repoSource, metadata core.ArtifactMetadata) bool {
	localSourceID := strings.TrimSpace(localSource.SourceID)
	storedSourceID := strings.TrimSpace(metadata.SourceID)
	if localSourceID != "" && storedSourceID != "" {
		return strings.EqualFold(localSourceID, storedSourceID)
	}
	localSourceURL := strings.TrimSpace(localSource.SourceURL)
	storedSourceURL := strings.TrimSpace(metadata.SourceURL)
	if localSourceURL != "" && storedSourceURL != "" {
		return strings.EqualFold(localSourceURL, storedSourceURL)
	}
	if localSourceID != "" {
		return strings.HasPrefix(strings.TrimSpace(metadata.ArtifactRef.ArtifactID), localSourceID)
	}
	return false
}

// compareUpdateSourceHeads compares local HEAD against the tracked remote target inside one local repository.
func compareUpdateSourceHeads(ctx context.Context, repoRoot string, localCommit string, remoteCommit string) (updateSourceRelation, int, int, error) {
	localCommit = strings.TrimSpace(localCommit)
	remoteCommit = strings.TrimSpace(remoteCommit)
	if localCommit == "" || remoteCommit == "" {
		return updateSourceRelationUnknown, 0, 0, nil
	}
	if strings.EqualFold(localCommit, remoteCommit) {
		return updateSourceRelationSame, 0, 0, nil
	}
	if _, err := runGit(ctx, repoRoot, "rev-parse", "--verify", "--quiet", remoteCommit+"^{commit}"); err != nil {
		return updateSourceRelationUnknown, 0, 0, nil
	}
	counts, err := runGit(ctx, repoRoot, "rev-list", "--left-right", "--count", remoteCommit+"..."+localCommit)
	if err != nil {
		return updateSourceRelationUnknown, 0, 0, fmt.Errorf("compare local HEAD to tracked remote target: %w", err)
	}
	remoteOnly, localOnly, err := parseLeftRightCommitCounts(counts)
	if err != nil {
		return updateSourceRelationUnknown, 0, 0, err
	}
	switch {
	case remoteOnly == 0 && localOnly == 0:
		return updateSourceRelationSame, 0, 0, nil
	case remoteOnly == 0:
		return updateSourceRelationLocalAhead, localOnly, 0, nil
	case localOnly == 0:
		return updateSourceRelationRemoteAhead, 0, remoteOnly, nil
	default:
		return updateSourceRelationDiverged, localOnly, remoteOnly, nil
	}
}

// normalizeUpdateSourceChoice returns one supported source-choice value.
func normalizeUpdateSourceChoice(value updateSourceChoice) updateSourceChoice {
	switch strings.ToLower(strings.TrimSpace(string(value))) {
	case string(updateSourceChoiceLocal):
		return updateSourceChoiceLocal
	case string(updateSourceChoiceRemote):
		return updateSourceChoiceRemote
	default:
		return updateSourceChoiceAuto
	}
}

// parseUpdateSourceChoice parses one CLI/TUI source-choice value.
func parseUpdateSourceChoice(value string) (updateSourceChoice, error) {
	choice := normalizeUpdateSourceChoice(updateSourceChoice(value))
	if strings.TrimSpace(value) == "" {
		return updateSourceChoiceAuto, nil
	}
	switch choice {
	case updateSourceChoiceAuto, updateSourceChoiceRemote, updateSourceChoiceLocal:
		return choice, nil
	default:
		return "", fmt.Errorf("source choice %q is invalid", value)
	}
}

// describeUpdateSourceConflict renders one operator-facing explanation for an unresolved local-vs-remote choice.
func describeUpdateSourceConflict(selection updateSourceSelection) string {
	switch selection.Relation {
	case updateSourceRelationLocalAhead:
		return fmt.Sprintf(
			"local checkout is %d commit(s) ahead of the tracked remote target; choose local HEAD or stay on remote",
			selection.LocalAhead,
		)
	case updateSourceRelationDiverged:
		return fmt.Sprintf(
			"local checkout diverged from the tracked remote target (local +%d / remote +%d); choose local HEAD or stay on remote",
			selection.LocalAhead,
			selection.RemoteAhead,
		)
	default:
		return "local checkout and tracked remote target could not be compared safely; choose local HEAD or stay on remote"
	}
}

// describeUpdateSourceSelection renders one operator-facing explanation for an accepted source choice.
func describeUpdateSourceSelection(selection updateSourceSelection, useLocal bool) string {
	target := "tracked remote target"
	if useLocal {
		target = "local checkout HEAD"
	}
	switch selection.Relation {
	case updateSourceRelationSame:
		return fmt.Sprintf("%s matches the tracked remote target", target)
	case updateSourceRelationLocalAhead:
		if useLocal {
			return fmt.Sprintf("using local checkout HEAD (%d commit(s) ahead of the tracked remote target)", selection.LocalAhead)
		}
		return fmt.Sprintf("keeping the tracked remote target while local HEAD is %d commit(s) ahead", selection.LocalAhead)
	case updateSourceRelationRemoteAhead:
		if useLocal {
			return fmt.Sprintf("using local checkout HEAD even though the tracked remote target is %d commit(s) ahead", selection.RemoteAhead)
		}
		return fmt.Sprintf("using the tracked remote target (%d commit(s) ahead of local HEAD)", selection.RemoteAhead)
	case updateSourceRelationDiverged:
		if useLocal {
			return fmt.Sprintf("using local checkout HEAD after divergence (local +%d / remote +%d)", selection.LocalAhead, selection.RemoteAhead)
		}
		return fmt.Sprintf("keeping the tracked remote target after divergence (local +%d / remote +%d)", selection.LocalAhead, selection.RemoteAhead)
	default:
		if useLocal {
			return "using local checkout HEAD because the tracked remote target could not be compared safely"
		}
		return "using the tracked remote target because the local checkout could not be compared safely"
	}
}

// joinUpdateReasons joins one existing plan reason with one source-choice explanation without duplicating text.
func joinUpdateReasons(existing string, sourceReason string) string {
	existing = strings.TrimSpace(existing)
	sourceReason = strings.TrimSpace(sourceReason)
	switch {
	case existing == "":
		return sourceReason
	case sourceReason == "":
		return existing
	case strings.EqualFold(existing, sourceReason):
		return existing
	default:
		return existing + "; " + sourceReason
	}
}

// resolveUpdateSourceHint returns one implicit local-source hint for the current process when possible.
func resolveUpdateSourceHint() string {
	if value := strings.TrimSpace(resolveCurrentUpdateSourceDirHint()); value != "" {
		return value
	}
	cwd, err := os.Getwd()
	if err != nil {
		return ""
	}
	return strings.TrimSpace(cwd)
}
