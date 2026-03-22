// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/cli/tui"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

const repoUpdatePickerLimit = 200

// RepoUpdateOption captures one metadata-backed lineage row for the TUI update picker.
type RepoUpdateOption struct {
	ArtifactID string
	Display    string
	Branch     string
	Metadata   core.ArtifactMetadata
	Stored     bool
	// ConfirmRequired reports whether the lineage still needs explicit policy adoption.
	ConfirmRequired bool
	// ConfirmationReason explains why the lineage needs manual adoption.
	ConfirmationReason string
}

// RepoUpdatePreview captures one lineage preview for the TUI update confirmation step.
type RepoUpdatePreview struct {
	ArtifactID string
	Display    string
	Branch     string
	Metadata   core.ArtifactMetadata
	Stored     bool
	// ConfirmRequired reports whether the lineage still needs explicit policy adoption.
	ConfirmRequired bool
	// ConfirmationReason explains why the lineage needs manual adoption.
	ConfirmationReason string
	// RequestedRef records the ref/tag/branch that the next update would request.
	RequestedRef string
	// TargetCommit records the resolved commit for the requested ref.
	TargetCommit string
	// ActionClass labels the expected work class for the previewed lineage.
	ActionClass string
	// Reason explains why the preview selected the final action class.
	Reason string
	// PlanError records an unsafe or failed preview result without aborting the response.
	PlanError string
}

// RepoUpdateOptions returns metadata-backed repo rows for the TUI update picker.
func (s *tuiService) RepoUpdateOptions(ctx context.Context) ([]RepoUpdateOption, error) {
	if s == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	storage, err := s.resolveUpdatePickerStorage()
	if err != nil {
		return nil, err
	}
	rows, err := queryRepoMetadataRows(ctx, storage, buildRepoUpdateMetadataQuery(repoUpdatePickerLimit))
	if err != nil {
		return nil, err
	}
	options := make([]RepoUpdateOption, 0, len(rows))
	for _, row := range rows {
		option, err := repoUpdateOptionFromListItem(row)
		if err != nil {
			return nil, err
		}
		options = append(options, option)
	}
	sort.Slice(options, func(left int, right int) bool {
		leftDisplay := strings.ToLower(strings.TrimSpace(options[left].Display))
		rightDisplay := strings.ToLower(strings.TrimSpace(options[right].Display))
		if leftDisplay == rightDisplay {
			if options[left].ArtifactID != options[right].ArtifactID {
				return options[left].ArtifactID < options[right].ArtifactID
			}
			return options[left].Branch < options[right].Branch
		}
		return leftDisplay < rightDisplay
	})
	if len(options) > repoUpdatePickerLimit {
		options = append([]RepoUpdateOption{}, options[:repoUpdatePickerLimit]...)
	}
	return options, nil
}

// RepoUpdatePreview returns one lineage preview for the TUI update confirmation step.
func (s *tuiService) RepoUpdatePreview(ctx context.Context, repoID string) (RepoUpdatePreview, error) {
	if s == nil || s.runner == nil {
		return RepoUpdatePreview{}, fmt.Errorf("tui service is not initialized")
	}
	storage, err := s.resolveUpdatePickerStorage()
	if err != nil {
		return RepoUpdatePreview{}, err
	}
	repoID = strings.TrimSpace(repoID)
	if repoID == "" {
		return RepoUpdatePreview{}, fmt.Errorf("artifact_id is empty")
	}
	ref, err := resolveUpdateArtifactRef(ctx, storage, repoID, "", s.runner.logger)
	if err != nil {
		return RepoUpdatePreview{}, err
	}
	metadata, ok, err := storage.LoadArtifactMetadata(ctx, ref)
	if err != nil {
		return RepoUpdatePreview{}, err
	}
	if !ok {
		return RepoUpdatePreview{}, fmt.Errorf("artifact metadata missing for %s", ref.String())
	}
	resolution := resolveStoredOrInferredUpdatePolicy(metadata)
	preview := RepoUpdatePreview{
		ArtifactID:         ref.ArtifactID,
		Display:            repoUpdateDisplay(ref),
		Branch:             ref.Branch,
		Metadata:           metadata,
		Stored:             resolution.Stored,
		ConfirmRequired:    resolution.ConfirmRequired,
		ConfirmationReason: strings.TrimSpace(resolution.ConfirmationReason),
	}
	tempBase := resolveIngestTempBase(s.runner.config)
	plan := buildArtifactUpdatePlan(ctx, tempBase, metadata)
	if plan.Policy != nil {
		preview.Stored = resolution.Stored || metadata.UpdatePolicy != nil
	}
	preview.RequestedRef = strings.TrimSpace(plan.RequestedRef)
	preview.TargetCommit = strings.TrimSpace(plan.TargetCommit)
	preview.ActionClass = string(plan.ActionClass)
	preview.Reason = strings.TrimSpace(plan.Reason)
	if plan.Err != nil {
		preview.PlanError = plan.Err.Error()
	}
	return preview, nil
}

// UpdateArtifactOptions returns dry-run update rows for the TUI picker.
func (s *tuiService) UpdateArtifactOptions(ctx context.Context) ([]tui.UpdateArtifactOption, error) {
	if s == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	repoOptions, err := s.RepoUpdateOptions(ctx)
	if err != nil {
		return nil, err
	}
	converted := make([]tui.UpdateArtifactOption, 0, len(repoOptions))
	tempBase := resolveIngestTempBase(s.runner.config)
	for _, option := range repoOptions {
		plan := buildArtifactUpdatePlan(ctx, tempBase, option.Metadata)
		converted = append(converted, tui.UpdateArtifactOption{
			ArtifactRef:  plan.Metadata.ArtifactRef.String(),
			Display:      option.Display,
			Branch:       option.Branch,
			Mode:         plan.modeString(),
			ActionClass:  string(plan.ActionClass),
			Reason:       strings.TrimSpace(plan.Reason),
			RequestedRef: strings.TrimSpace(plan.RequestedRef),
			TargetCommit: strings.TrimSpace(plan.TargetCommit),
			Selectable:   plan.ActionClass.actionable() && plan.Err == nil,
		})
	}
	sort.SliceStable(converted, func(left int, right int) bool {
		leftLabel := strings.ToLower(strings.TrimSpace(converted[left].Display))
		rightLabel := strings.ToLower(strings.TrimSpace(converted[right].Display))
		if leftLabel != rightLabel {
			return leftLabel < rightLabel
		}
		return strings.ToLower(strings.TrimSpace(converted[left].ArtifactRef)) < strings.ToLower(strings.TrimSpace(converted[right].ArtifactRef))
	})
	return converted, nil
}

// UpdateArtifacts executes one batch update for the selected lineages.
func (s *tuiService) UpdateArtifacts(ctx context.Context, req tui.UpdateArtifactsRequest) error {
	if s == nil || s.runner == nil {
		return fmt.Errorf("tui service is not initialized")
	}
	storage, err := s.resolveUpdatePickerStorage()
	if err != nil {
		return err
	}
	tempBase := resolveIngestTempBase(s.runner.config)
	artifactRefs := normalizeUpdateRequestArtifactRefs(req.ArtifactRefs)
	if len(artifactRefs) == 0 {
		return fmt.Errorf("no artifact refs were selected")
	}
	for _, artifactRefValue := range artifactRefs {
		ref, err := resolveUpdateArtifactRef(ctx, storage, artifactRefValue, "", s.runner.logger)
		if err != nil {
			return err
		}
		metadata, ok, err := storage.LoadArtifactMetadata(ctx, ref)
		if err != nil {
			return err
		}
		if !ok {
			return fmt.Errorf("artifact metadata missing for %s", ref.String())
		}
		plan := buildArtifactUpdatePlan(ctx, tempBase, metadata)
		if plan.Err != nil {
			return fmt.Errorf("plan update for %s: %w", ref.String(), plan.Err)
		}
		if !plan.ActionClass.actionable() {
			reason := strings.TrimSpace(plan.Reason)
			if reason == "" {
				reason = "update is not actionable"
			}
			return fmt.Errorf("artifact %s is not actionable: %s", ref.String(), reason)
		}
		if err := s.runner.executeArtifactUpdatePlan(ctx, updateOptions{}, plan); err != nil {
			return err
		}
	}
	return nil
}

// SetUpdatePolicy persists one explicit update policy selection from the TUI.
func (s *tuiService) SetUpdatePolicy(ctx context.Context, req tui.UpdatePolicyRequest) error {
	if s == nil || s.runner == nil {
		return fmt.Errorf("tui service is not initialized")
	}
	storage, err := s.resolveUpdatePickerStorage()
	if err != nil {
		return err
	}
	artifactRefValue := strings.TrimSpace(req.ArtifactRef)
	if artifactRefValue == "" {
		return fmt.Errorf("artifact_ref is empty")
	}
	mode := core.ArtifactUpdateMode(strings.TrimSpace(req.Mode))
	ref, err := resolveUpdateArtifactRef(ctx, storage, artifactRefValue, "", s.runner.logger)
	if err != nil {
		return err
	}
	metadata, ok, err := storage.LoadArtifactMetadata(ctx, ref)
	if err != nil {
		return err
	}
	if !ok {
		return fmt.Errorf("artifact metadata missing for %s", ref.String())
	}
	resolution := resolveStoredOrInferredUpdatePolicy(metadata)
	policy, err := resolveModeSelectionPolicy(metadata, resolution, mode, true)
	if err != nil {
		return err
	}
	metadata.UpdatePolicy = policy.Clone()
	return storage.UpsertArtifactMetadata(ctx, metadata)
}

// resolveUpdatePickerStorage resolves the Dgraph storage backing TUI update flows.
func (s *tuiService) resolveUpdatePickerStorage() (ports.StoragePort, error) {
	if s == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	return s.runner.resolveUpdateStorage("", "")
}

// repoUpdateOptionFromListItem converts one metadata row into a TUI update picker option.
func repoUpdateOptionFromListItem(item repoListItem) (RepoUpdateOption, error) {
	metadata, err := repoListItemToArtifactMetadata(item)
	if err != nil {
		return RepoUpdateOption{}, err
	}
	resolution := resolveStoredOrInferredUpdatePolicy(metadata)
	ref := metadata.ArtifactRef
	return RepoUpdateOption{
		ArtifactID:         ref.ArtifactID,
		Display:            repoUpdateDisplay(ref),
		Branch:             ref.Branch,
		Metadata:           metadata,
		Stored:             resolution.Stored,
		ConfirmRequired:    resolution.ConfirmRequired,
		ConfirmationReason: strings.TrimSpace(resolution.ConfirmationReason),
	}, nil
}

// repoListItemToArtifactMetadata converts one list row into artifact metadata.
func repoListItemToArtifactMetadata(item repoListItem) (core.ArtifactMetadata, error) {
	artifactRef, err := parseArtifactRef(strings.TrimSpace(item.ArtifactRef))
	if err != nil {
		return core.ArtifactMetadata{}, err
	}
	if strings.TrimSpace(artifactRef.Branch) == "" {
		artifactRef.Branch = strings.TrimSpace(item.Branch)
	}
	metadata := core.ArtifactMetadata{
		ArtifactRef:          artifactRef,
		SourceURL:            strings.TrimSpace(item.SourceURL),
		ArtifactSubpath:      strings.TrimSpace(item.ArtifactSubpath),
		CurrentSnapshot:      item.CurrentSnapshot,
		IngestSnapshot:       item.IngestSnapshot,
		LastProcessedCommit:  strings.TrimSpace(item.LastProcessedCommit),
		LastProcessedTag:     strings.TrimSpace(item.LastProcessedTag),
		LastStructuralCommit: strings.TrimSpace(item.LastStructuralCommit),
		LatestTag:            strings.TrimSpace(item.LatestTag),
		LatestRelease:        strings.TrimSpace(item.LatestRelease),
		ModuleVersion:        strings.TrimSpace(item.ModuleVersion),
		GitDescribe:          strings.TrimSpace(item.GitDescribe),
		EnrichmentStatus:     core.EnrichmentStatus(strings.TrimSpace(item.EnrichmentStatus)),
		SummaryAvailable:     item.SummaryAvailable,
	}
	if strings.TrimSpace(item.ProcessedAt) != "" {
		parsed, err := time.Parse(time.RFC3339Nano, strings.TrimSpace(item.ProcessedAt))
		if err == nil {
			metadata.ProcessedAt = parsed
		}
	}
	if strings.TrimSpace(item.UpdatePolicy) != "" {
		var policy core.ArtifactUpdatePolicy
		if err := json.Unmarshal([]byte(item.UpdatePolicy), &policy); err != nil {
			return core.ArtifactMetadata{}, fmt.Errorf("decode update policy for %s: %w", artifactRef.String(), err)
		}
		metadata.UpdatePolicy = policy.Clone()
	}
	return metadata, nil
}

// repoUpdateDisplay renders one artifact lineage label for update pickers and previews.
func repoUpdateDisplay(ref core.ArtifactRef) string {
	if strings.TrimSpace(ref.ArtifactID) == "" {
		return ""
	}
	display := ref.ArtifactID
	if input, ok := ownerRepoFromRepoID(ref.ArtifactID); ok {
		display = input
	}
	if strings.TrimSpace(ref.Branch) != "" {
		display += "@" + strings.TrimSpace(ref.Branch)
	}
	return display
}

// normalizeUpdateRequestArtifactRefs trims, dedupes, and preserves request order for update execution.
func normalizeUpdateRequestArtifactRefs(values []string) []string {
	normalized := make([]string, 0, len(values))
	seen := map[string]struct{}{}
	for _, value := range values {
		value = strings.TrimSpace(value)
		if value == "" {
			continue
		}
		if _, ok := seen[value]; ok {
			continue
		}
		seen[value] = struct{}{}
		normalized = append(normalized, value)
	}
	return normalized
}
