// Package structural orchestrates structural ingest for code.
package structural

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// applyVersionMetadata hydrates versioning metadata for the current impacted batch.
func (s *Service) applyVersionMetadata(ctx context.Context, req Request, batch *core.StructuralBatch, changes structuralChangeSet) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	if batch == nil {
		return fmt.Errorf("batch is nil")
	}
	commit := strings.TrimSpace(req.Commit)

	projectMeta, err := s.storage.LookupProjects(ctx, req.ArtifactRef, idsForProjects(batch.Projects))
	if err != nil {
		return err
	}
	projectIntroduced, err := s.storage.LookupProjectsIntroduced(ctx, req.ArtifactRef, idsForProjects(batch.Projects))
	if err != nil {
		return err
	}
	packageMeta, err := s.storage.LookupPackages(ctx, req.ArtifactRef, idsForPackages(batch.Packages))
	if err != nil {
		return err
	}
	packageIntroduced, err := s.storage.LookupPackagesIntroduced(ctx, req.ArtifactRef, idsForPackages(batch.Packages))
	if err != nil {
		return err
	}
	blockMeta, err := s.storage.LookupBlocks(ctx, req.ArtifactRef, idsForBlocks(batch.Blocks))
	if err != nil {
		return err
	}
	blockIntroduced, err := s.storage.LookupBlocksIntroduced(ctx, req.ArtifactRef, idsForBlocks(batch.Blocks))
	if err != nil {
		return err
	}

	for i, project := range batch.Projects {
		meta, ok := projectMeta[project.ID]
		introMeta, hasIntro := projectIntroduced[project.ID]
		_, definitionChanged := changes.ProjectIDs[project.ID]
		introVersion, introCommit, defStart, defEnd, defCommitStart, defCommitEnd, latest := resolveMetadata(meta, ok, introMeta, hasIntro, definitionChanged, commit, project.Version)
		project.IntroducedVersion = introVersion
		project.IntroducedCommit = introCommit
		project.DefinitionVersionStart = defStart
		project.DefinitionVersionEnd = defEnd
		project.DefinitionSnapshotStart = resolveDefinitionSnapshotStart(meta, ok, definitionChanged, project.Snapshot.Start)
		project.DefinitionSnapshotEnd = resolveDefinitionSnapshotEnd(meta, ok, definitionChanged, project.Snapshot.End)
		project.DefinitionCommitStart = defCommitStart
		project.DefinitionCommitEnd = defCommitEnd
		project.LatestCommit = latest
		project.VersionSemverStr = req.VersionSemverStr
		project.VersionTimestamp = req.VersionTimestamp
		batch.Projects[i] = project
	}

	for i, pkg := range batch.Packages {
		meta, ok := packageMeta[pkg.ID]
		introMeta, hasIntro := packageIntroduced[pkg.ID]
		_, definitionChanged := changes.PackageIDs[pkg.ID]
		introVersion, introCommit, defStart, defEnd, defCommitStart, defCommitEnd, latest := resolveMetadata(meta, ok, introMeta, hasIntro, definitionChanged, commit, pkg.Version)
		pkg.IntroducedVersion = introVersion
		pkg.IntroducedCommit = introCommit
		pkg.DefinitionVersionStart = defStart
		pkg.DefinitionVersionEnd = defEnd
		pkg.DefinitionSnapshotStart = resolveDefinitionSnapshotStart(meta, ok, definitionChanged, pkg.Snapshot.Start)
		pkg.DefinitionSnapshotEnd = resolveDefinitionSnapshotEnd(meta, ok, definitionChanged, pkg.Snapshot.End)
		pkg.DefinitionCommitStart = defCommitStart
		pkg.DefinitionCommitEnd = defCommitEnd
		pkg.LatestCommit = latest
		pkg.VersionSemverStr = req.VersionSemverStr
		pkg.VersionTimestamp = req.VersionTimestamp
		batch.Packages[i] = pkg
	}

	for i, block := range batch.Blocks {
		meta, ok := blockMeta[block.ID]
		introMeta, hasIntro := blockIntroduced[block.ID]
		_, definitionChanged := changes.BlockIDs[block.ID]
		introVersion, introCommit, defStart, defEnd, defCommitStart, defCommitEnd, latest := resolveMetadata(meta, ok, introMeta, hasIntro, definitionChanged, commit, block.Version)
		block.IntroducedVersion = introVersion
		block.IntroducedCommit = introCommit
		block.DefinitionVersionStart = defStart
		block.DefinitionVersionEnd = defEnd
		block.DefinitionSnapshotStart = resolveDefinitionSnapshotStart(meta, ok, definitionChanged, block.Snapshot.Start)
		block.DefinitionSnapshotEnd = resolveDefinitionSnapshotEnd(meta, ok, definitionChanged, block.Snapshot.End)
		block.DefinitionCommitStart = defCommitStart
		block.DefinitionCommitEnd = defCommitEnd
		block.LatestCommit = latest
		block.VersionSemverStr = req.VersionSemverStr
		block.VersionTimestamp = req.VersionTimestamp
		batch.Blocks[i] = block
	}

	return nil
}

// closePriorVersions closes prior current rows using the observed current world and the impacted persisted set.
func (s *Service) closePriorVersions(ctx context.Context, req Request, observed core.StructuralBatch, persisted core.StructuralBatch, changes structuralChangeSet) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	versionEnd, snapshotEnd, err := s.previousLineageEnds(ctx, req.ArtifactRef, req.Snapshot.Start, req.Version.Start)
	if err != nil {
		return err
	}
	if snapshotEnd <= 0 {
		// No prior snapshot exists, so nothing to close.
		return nil
	}

	blockDefIDs := mapKeys(changes.BlockIDs)
	packageDefIDs := mapKeys(changes.PackageIDs)
	projectDefIDs := mapKeys(changes.ProjectIDs)

	currentStart := req.Snapshot.Start
	commitEnd := strings.TrimSpace(req.Commit)
	if req.FullSnapshot {
		if err := s.closeMissingSnapshotNodes(ctx, req, observed, versionEnd, snapshotEnd, currentStart, commitEnd); err != nil {
			return err
		}
	} else {
		if err := s.closeMissingDefinitionBlocks(ctx, req, observed, versionEnd, snapshotEnd, currentStart, commitEnd); err != nil {
			return err
		}
	}
	if err := s.storage.CloseBlocksDefinition(ctx, req.ArtifactRef, blockDefIDs, versionEnd, snapshotEnd, commitEnd, req.VersionTimestamp, currentStart); err != nil {
		return err
	}
	if err := s.storage.ClosePackagesDefinition(ctx, req.ArtifactRef, uniqueStrings(packageDefIDs), versionEnd, snapshotEnd, commitEnd, req.VersionTimestamp, currentStart); err != nil {
		return err
	}
	if err := s.storage.CloseProjectsDefinition(ctx, req.ArtifactRef, uniqueStrings(projectDefIDs), versionEnd, snapshotEnd, commitEnd, req.VersionTimestamp, currentStart); err != nil {
		return err
	}
	if err := s.storage.CloseBlocks(ctx, req.ArtifactRef, idsForBlocks(persisted.Blocks), versionEnd, snapshotEnd, req.VersionTimestamp, currentStart); err != nil {
		return err
	}
	if err := s.storage.ClosePackages(ctx, req.ArtifactRef, idsForPackages(persisted.Packages), versionEnd, snapshotEnd, req.VersionTimestamp, currentStart); err != nil {
		return err
	}
	if err := s.storage.CloseProjects(ctx, req.ArtifactRef, idsForProjects(persisted.Projects), versionEnd, snapshotEnd, req.VersionTimestamp, currentStart); err != nil {
		return err
	}
	return nil
}

// closeMissingDefinitionBlocks closes prior-snapshot blocks removed from changed files during diff ingest.
func (s *Service) closeMissingDefinitionBlocks(ctx context.Context, req Request, batch core.StructuralBatch, versionEnd int64, snapshotEnd int64, currentStart int64, commitEnd string) error {
	definitionPaths, err := normalizeStoredFilePathSet(req.RootDir, req.DefinitionPaths)
	if err != nil {
		return err
	}
	if len(definitionPaths) == 0 {
		return nil
	}
	pathClauses := make([]string, 0, len(definitionPaths))
	for path := range definitionPaths {
		pathClauses = append(pathClauses, fmt.Sprintf("eq(file_path, %q)", path))
	}
	if len(pathClauses) == 0 {
		return nil
	}
	scope := fmt.Sprintf("eq(artifact_ref, %q) AND ((le(snapshot_start, %d) AND ge(snapshot_end, %d)) OR (NOT has(snapshot_start) AND le(version_start, %d) AND ge(version_end, %d))) AND (%s)", strings.TrimSpace(req.ArtifactRef.String()), snapshotEnd, snapshotEnd, snapshotEnd, snapshotEnd, strings.Join(pathClauses, " OR "))
	if branch := strings.TrimSpace(req.ArtifactRef.Branch); branch != "" {
		scope = fmt.Sprintf("%s AND eq(branch, %q)", scope, branch)
	}
	query := fmt.Sprintf(`{
  blocks(func: type(code.Block)) @filter(%s) { id }
}`, scope)
	raw, err := s.storage.Query(ctx, query, nil)
	if err != nil {
		return fmt.Errorf("load previous definition block ids: %w", err)
	}
	var envelope struct {
		Data json.RawMessage `json:"data"`
	}
	if err := json.Unmarshal(raw, &envelope); err == nil && len(envelope.Data) > 0 {
		raw = envelope.Data
	}
	var prior struct {
		Blocks []idRecord `json:"blocks"`
	}
	if err := json.Unmarshal(raw, &prior); err != nil {
		return fmt.Errorf("decode previous definition block ids: %w", err)
	}
	currentBlockIDs := make([]string, 0, len(batch.Blocks))
	for _, block := range batch.Blocks {
		if _, ok := definitionPaths[block.FilePath]; !ok {
			continue
		}
		currentBlockIDs = append(currentBlockIDs, block.ID)
	}
	missingBlocks := missingIDs(extractIDList(prior.Blocks), currentBlockIDs)
	if len(missingBlocks) == 0 {
		return nil
	}
	if err := s.storage.CloseBlocksDefinition(ctx, req.ArtifactRef, missingBlocks, versionEnd, snapshotEnd, commitEnd, req.VersionTimestamp, currentStart); err != nil {
		return err
	}
	if err := s.storage.CloseBlocks(ctx, req.ArtifactRef, missingBlocks, versionEnd, snapshotEnd, req.VersionTimestamp, currentStart); err != nil {
		return err
	}
	return nil
}

// closeMissingSnapshotNodes closes prior-snapshot nodes that disappeared from a full backfill/bootstrap snapshot.
func (s *Service) closeMissingSnapshotNodes(ctx context.Context, req Request, batch core.StructuralBatch, versionEnd int64, snapshotEnd int64, currentStart int64, commitEnd string) error {
	scope := fmt.Sprintf("eq(artifact_ref, %q) AND ((le(snapshot_start, %d) AND ge(snapshot_end, %d)) OR (NOT has(snapshot_start) AND le(version_start, %d) AND ge(version_end, %d)))", strings.TrimSpace(req.ArtifactRef.String()), snapshotEnd, snapshotEnd, snapshotEnd, snapshotEnd)
	if branch := strings.TrimSpace(req.ArtifactRef.Branch); branch != "" {
		scope = fmt.Sprintf("%s AND eq(branch, %q)", scope, branch)
	}
	query := fmt.Sprintf(`{
  blocks(func: type(code.Block)) @filter(%s) { id }
  packages(func: type(code.Package)) @filter(%s) { id }
  projects(func: type(code.Project)) @filter(%s) { id }
}`, scope, scope, scope)
	raw, err := s.storage.Query(ctx, query, nil)
	if err != nil {
		return fmt.Errorf("load previous snapshot ids: %w", err)
	}
	var envelope struct {
		Data json.RawMessage `json:"data"`
	}
	if err := json.Unmarshal(raw, &envelope); err == nil && len(envelope.Data) > 0 {
		raw = envelope.Data
	}
	var prior struct {
		Blocks   []idRecord `json:"blocks"`
		Packages []idRecord `json:"packages"`
		Projects []idRecord `json:"projects"`
	}
	if err := json.Unmarshal(raw, &prior); err != nil {
		return fmt.Errorf("decode previous snapshot ids: %w", err)
	}
	missingBlocks := missingIDs(extractIDList(prior.Blocks), idsForBlocks(batch.Blocks))
	missingPackages := missingIDs(extractIDList(prior.Packages), idsForPackages(batch.Packages))
	missingProjects := missingIDs(extractIDList(prior.Projects), idsForProjects(batch.Projects))
	if err := s.storage.CloseBlocksDefinition(ctx, req.ArtifactRef, missingBlocks, versionEnd, snapshotEnd, commitEnd, req.VersionTimestamp, currentStart); err != nil {
		return err
	}
	if err := s.storage.ClosePackagesDefinition(ctx, req.ArtifactRef, missingPackages, versionEnd, snapshotEnd, commitEnd, req.VersionTimestamp, currentStart); err != nil {
		return err
	}
	if err := s.storage.CloseProjectsDefinition(ctx, req.ArtifactRef, missingProjects, versionEnd, snapshotEnd, commitEnd, req.VersionTimestamp, currentStart); err != nil {
		return err
	}
	if err := s.storage.CloseBlocks(ctx, req.ArtifactRef, missingBlocks, versionEnd, snapshotEnd, req.VersionTimestamp, currentStart); err != nil {
		return err
	}
	if err := s.storage.ClosePackages(ctx, req.ArtifactRef, missingPackages, versionEnd, snapshotEnd, req.VersionTimestamp, currentStart); err != nil {
		return err
	}
	if err := s.storage.CloseProjects(ctx, req.ArtifactRef, missingProjects, versionEnd, snapshotEnd, req.VersionTimestamp, currentStart); err != nil {
		return err
	}
	return nil
}

// resolveMetadata determines the metadata values for the next node version.
func resolveMetadata(existing core.NodeMetadata, hasExisting bool, introduced core.NodeMetadata, hasIntroduced bool, definitionChanged bool, commit string, version core.VersionInterval) (int64, string, int64, int64, string, string, string) {
	introducedVersion := version.Start
	introducedCommit := ""
	definitionStart := version.Start
	definitionEnd := version.End
	definitionCommitStart := commit
	definitionCommitEnd := ""
	if hasIntroduced {
		if introduced.IntroducedVersion != 0 {
			introducedVersion = introduced.IntroducedVersion
		}
		if introduced.IntroducedCommit != "" {
			introducedCommit = introduced.IntroducedCommit
		}
	} else if hasExisting {
		if existing.IntroducedVersion != 0 {
			introducedVersion = existing.IntroducedVersion
		}
		if existing.IntroducedCommit != "" {
			introducedCommit = existing.IntroducedCommit
		}
	} else {
		introducedCommit = commit
	}
	if hasExisting && !definitionChanged {
		definitionStart = existing.DefinitionVersionStart
		definitionEnd = existing.DefinitionVersionEnd
		definitionCommitStart = existing.DefinitionCommitStart
		definitionCommitEnd = existing.DefinitionCommitEnd
	}
	return introducedVersion, introducedCommit, definitionStart, definitionEnd, definitionCommitStart, definitionCommitEnd, commit
}

// resolveDefinitionSnapshotStart carries forward definition snapshot lineage until content changes.
func resolveDefinitionSnapshotStart(existing core.NodeMetadata, hasExisting bool, definitionChanged bool, snapshotStart int64) int64 {
	if hasExisting && !definitionChanged && existing.DefinitionSnapshotStart > 0 {
		return existing.DefinitionSnapshotStart
	}
	return snapshotStart
}

// resolveDefinitionSnapshotEnd carries forward definition snapshot lineage until content changes.
func resolveDefinitionSnapshotEnd(existing core.NodeMetadata, hasExisting bool, definitionChanged bool, snapshotEnd int64) int64 {
	if hasExisting && !definitionChanged && existing.DefinitionSnapshotEnd > 0 {
		return existing.DefinitionSnapshotEnd
	}
	return snapshotEnd
}

// idRecord captures an ID payload when decoding DQL snapshot lists.
type idRecord struct {
	ID string `json:"id"`
}

// extractIDList returns unique IDs in encounter order.
func extractIDList(entries []idRecord) []string {
	ids := make([]string, 0, len(entries))
	seen := make(map[string]struct{}, len(entries))
	for _, entry := range entries {
		id := strings.TrimSpace(entry.ID)
		if id == "" {
			continue
		}
		if _, ok := seen[id]; ok {
			continue
		}
		seen[id] = struct{}{}
		ids = append(ids, id)
	}
	return ids
}

// missingIDs returns IDs present in prior but absent in current.
func missingIDs(prior []string, current []string) []string {
	if len(prior) == 0 {
		return nil
	}
	currentSet := make(map[string]struct{}, len(current))
	for _, id := range current {
		currentSet[strings.TrimSpace(id)] = struct{}{}
	}
	missing := make([]string, 0, len(prior))
	for _, id := range prior {
		id = strings.TrimSpace(id)
		if id == "" {
			continue
		}
		if _, ok := currentSet[id]; ok {
			continue
		}
		missing = append(missing, id)
	}
	return missing
}

// idsForProjects returns project IDs for a batch.
func idsForProjects(projects []core.Project) []string {
	ids := make([]string, 0, len(projects))
	for _, project := range projects {
		ids = append(ids, project.ID)
	}
	return ids
}

// idsForPackages returns package IDs for a batch.
func idsForPackages(packages []core.Package) []string {
	ids := make([]string, 0, len(packages))
	for _, pkg := range packages {
		ids = append(ids, pkg.ID)
	}
	return ids
}

// idsForBlocks returns block IDs for a batch.
func idsForBlocks(blocks []core.Block) []string {
	ids := make([]string, 0, len(blocks))
	for _, block := range blocks {
		ids = append(ids, block.ID)
	}
	return ids
}

// uniqueStrings returns a de-duplicated slice of strings.
func uniqueStrings(values []string) []string {
	seen := make(map[string]struct{}, len(values))
	unique := make([]string, 0, len(values))
	for _, value := range values {
		if _, ok := seen[value]; ok {
			continue
		}
		seen[value] = struct{}{}
		unique = append(unique, value)
	}
	return unique
}

// mapKeys returns sorted keys from a string-set map.
func mapKeys(values map[string]struct{}) []string {
	if len(values) == 0 {
		return nil
	}
	keys := make([]string, 0, len(values))
	for value := range values {
		value = strings.TrimSpace(value)
		if value == "" {
			continue
		}
		keys = append(keys, value)
	}
	return uniqueStrings(keys)
}
