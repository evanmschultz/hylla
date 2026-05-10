// Package dgraph provides Dgraph-specific storage adapters.
package dgraph

import (
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"strconv"
	"strings"
	"sync"

	"github.com/evanmschultz/hylla/internal/core"
)

// Storage implements the storage port backed by Dgraph.
type Storage struct {
	addr string
	// schema stores the canonical Dgraph schema text used by InstallSchema.
	schema string
	// schemaSetter overrides schema mutation for adapter tests.
	schemaSetter SchemaSetter
	// schemaMu guards schema installation state.
	schemaMu sync.Mutex
	// schemaInstalled reports whether the schema has been applied successfully for this adapter.
	schemaInstalled bool
	// schemaInstalling reports whether a goroutine is currently applying the schema.
	schemaInstalling bool
	// schemaWait is closed when the current schema install attempt finishes.
	schemaWait chan struct{}
	// mu guards lazy client initialization and close.
	mu sync.Mutex
	// client caches the lazily opened Dgraph client.
	client *Client
}

// maxInt64Value is the sentinel for open-ended version intervals.
const maxInt64Value = int64(^uint64(0) >> 1)

// effectiveSnapshotInterval falls back to the legacy version interval when snapshot values are absent.
func effectiveSnapshotInterval(snapshot core.VersionInterval, version core.VersionInterval) core.VersionInterval {
	if snapshot.Start <= 0 {
		snapshot.Start = version.Start
	}
	if snapshot.End <= 0 {
		snapshot.End = version.End
	}
	return snapshot
}

// effectiveDefinitionSnapshotInterval falls back to definition version bounds when snapshot bounds are absent.
func effectiveDefinitionSnapshotInterval(start int64, end int64, versionStart int64, versionEnd int64) (int64, int64) {
	if start <= 0 {
		start = versionStart
	}
	if end <= 0 {
		end = versionEnd
	}
	return start, end
}

// effectiveSnapshotStart returns the stored snapshot start or falls back to the legacy version start.
func effectiveSnapshotStart(snapshotStart int64, versionStart int64) int64 {
	if snapshotStart > 0 {
		return snapshotStart
	}
	return versionStart
}

// effectiveSnapshotEnd returns the stored snapshot end or falls back to the legacy version end.
func effectiveSnapshotEnd(snapshotEnd int64, versionEnd int64) int64 {
	if snapshotEnd > 0 {
		return snapshotEnd
	}
	return versionEnd
}

// openSnapshotFilter returns a compatibility filter for currently open structural rows.
func openSnapshotFilter() string {
	return fmt.Sprintf("(eq(snapshot_end, %d) OR (NOT has(snapshot_end) AND eq(version_end, %d)))", maxInt64Value, maxInt64Value)
}

// snapshotAtFilter returns a compatibility filter for rows active at one snapshot.
func snapshotAtFilter(snapshot int64) string {
	if snapshot <= 0 {
		return openSnapshotFilter()
	}
	return fmt.Sprintf("((le(snapshot_start, %d) AND ge(snapshot_end, %d)) OR (NOT has(snapshot_start) AND le(version_start, %d) AND ge(version_end, %d)))", snapshot, snapshot, snapshot, snapshot)
}

// beforeSnapshotFilter returns a compatibility filter for rows opened before one snapshot.
func beforeSnapshotFilter(snapshot int64) string {
	if snapshot <= 0 {
		return ""
	}
	return fmt.Sprintf("(lt(snapshot_start, %d) OR (NOT has(snapshot_start) AND lt(version_start, %d)))", snapshot, snapshot)
}

// edgeIDRef decodes a raw UID edge target with its stable logical ID.
type edgeIDRef struct {
	ID string `json:"id"`
}

// dependencyFacetRef decodes a raw block dependency edge plus its structural facets.
type dependencyFacetRef struct {
	ID       string `json:"id"`
	Async    bool   `json:"code.depends_on|async"`
	Deferred bool   `json:"code.depends_on|deferred"`
	Line     int    `json:"code.depends_on|line"`
	Column   int    `json:"code.depends_on|col"`
}

// packageDepFacetRef decodes a raw package dependency edge plus its module_version facet.
type packageDepFacetRef struct {
	ID            string `json:"id"`
	ModuleVersion string `json:"code.depends_on_package|module_version"`
}

// resolvedCommitMembership normalizes commit membership and always includes the latest commit when present.
func resolvedCommitMembership(latestCommit string, memberships []string) []string {
	values := uniqueStrings(memberships)
	if latestCommit = strings.TrimSpace(latestCommit); latestCommit != "" {
		values = append(values, latestCommit)
	}
	return uniqueStrings(values)
}

// writeCommitMembership writes the normalized commit_membership predicate for a live row.
func writeCommitMembership(builder *strings.Builder, subject string, latestCommit string, memberships []string) {
	writeStrings(builder, subject, "commit_membership", resolvedCommitMembership(latestCommit, memberships))
}

// NewStorage prepares a Dgraph-backed storage adapter.
func NewStorage(addr, schema string) (*Storage, error) {
	addr = strings.TrimSpace(addr)
	if addr == "" {
		return nil, fmt.Errorf("dgraph address is empty")
	}
	return &Storage{
		addr:   addr,
		schema: strings.TrimSpace(schema),
	}, nil
}

// InstallSchema applies the configured schema to Dgraph.
func (s *Storage) InstallSchema(ctx context.Context) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	if s.schema == "" {
		return fmt.Errorf("schema is empty")
	}
	setter, err := s.getSchemaSetter(ctx)
	if err != nil {
		return err
	}
	if err := s.installSchemaOnce(ctx, setter); err != nil {
		return fmt.Errorf("install schema: %w", err)
	}
	return nil
}

// installSchemaOnce applies the schema once per adapter instance and serializes concurrent callers.
func (s *Storage) installSchemaOnce(ctx context.Context, setter SchemaSetter) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	if setter == nil {
		return fmt.Errorf("schema setter is nil")
	}
	for {
		s.schemaMu.Lock()
		if s.schemaInstalled {
			s.schemaMu.Unlock()
			return nil
		}
		if !s.schemaInstalling {
			s.schemaInstalling = true
			s.schemaWait = make(chan struct{})
			s.schemaMu.Unlock()
			break
		}
		wait := s.schemaWait
		s.schemaMu.Unlock()
		select {
		case <-wait:
		case <-ctx.Done():
			return ctx.Err()
		}
	}
	err := setter.SetSchema(ctx, s.schema)
	s.schemaMu.Lock()
	s.schemaInstalling = false
	if err == nil {
		s.schemaInstalled = true
	}
	wait := s.schemaWait
	s.schemaWait = nil
	s.schemaMu.Unlock()
	if wait != nil {
		close(wait)
	}
	return err
}

// Query executes a read-only DQL query with optional variables.
func (s *Storage) Query(ctx context.Context, query string, vars map[string]string) ([]byte, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	if len(vars) == 0 {
		return client.Query(ctx, query)
	}
	return client.QueryWithVars(ctx, query, vars)
}

// WriteStructural persists a structural ingest batch in Dgraph.
func (s *Storage) WriteStructural(ctx context.Context, batch core.StructuralBatch) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}

	builder := &strings.Builder{}
	idToBlank := make(map[string]string)
	containsIDsByParent := make(map[string][]string)
	blockDepsBySource := make(map[string][]string)
	packageDepsBySource := make(map[string][]string)
	packageDepVersionsBySource := make(map[string]map[string]string)
	definesValueBySource := make(map[string]string)
	blankFor := func(id string) string {
		if id == "" {
			return ""
		}
		if val, ok := idToBlank[id]; ok {
			return val
		}
		blank := fmt.Sprintf("_:n%d", len(idToBlank)+1)
		idToBlank[id] = blank
		return blank
	}

	artifactRef, ok := batchArtifactRef(batch)
	if !ok {
		return nil
	}

	projectEdgeIDs := make(map[string]struct{})
	packageEdgeIDs := make(map[string]struct{})
	blockEdgeIDs := make(map[string]struct{})
	for _, edge := range batch.ContainsEdges {
		parentID := strings.TrimSpace(edge.ParentID)
		childID := strings.TrimSpace(edge.ChildID)
		if parentID != "" && childID != "" {
			containsIDsByParent[parentID] = append(containsIDsByParent[parentID], childID)
		}
		if _, ok := idToBlank[edge.ParentID]; !ok {
			projectEdgeIDs[edge.ParentID] = struct{}{}
			packageEdgeIDs[edge.ParentID] = struct{}{}
			blockEdgeIDs[edge.ParentID] = struct{}{}
		}
		if _, ok := idToBlank[edge.ChildID]; !ok {
			packageEdgeIDs[edge.ChildID] = struct{}{}
			blockEdgeIDs[edge.ChildID] = struct{}{}
		}
	}
	for _, dep := range batch.BlockDependencies {
		sourceID := strings.TrimSpace(dep.FromID)
		targetID := strings.TrimSpace(dep.ToID)
		if sourceID != "" && targetID != "" {
			blockDepsBySource[sourceID] = append(blockDepsBySource[sourceID], targetID)
		}
		if _, ok := idToBlank[dep.FromID]; !ok {
			blockEdgeIDs[dep.FromID] = struct{}{}
		}
		if _, ok := idToBlank[dep.ToID]; !ok {
			blockEdgeIDs[dep.ToID] = struct{}{}
		}
	}
	for _, edge := range batch.DefinesValueEdges {
		sourceID := strings.TrimSpace(edge.FromID)
		targetID := strings.TrimSpace(edge.ToID)
		if sourceID != "" && targetID != "" {
			definesValueBySource[sourceID] = targetID
		}
		if _, ok := idToBlank[edge.FromID]; !ok {
			blockEdgeIDs[edge.FromID] = struct{}{}
		}
		if _, ok := idToBlank[edge.ToID]; !ok {
			blockEdgeIDs[edge.ToID] = struct{}{}
		}
	}
	for _, dep := range batch.PackageDependencies {
		sourceID := strings.TrimSpace(dep.FromID)
		targetID := strings.TrimSpace(dep.ToID)
		if sourceID != "" && targetID != "" {
			packageDepsBySource[sourceID] = append(packageDepsBySource[sourceID], targetID)
			if packageDepVersionsBySource[sourceID] == nil {
				packageDepVersionsBySource[sourceID] = make(map[string]string)
			}
			packageDepVersionsBySource[sourceID][targetID] = strings.TrimSpace(dep.ModuleVersion)
		}
	}
	projectUIDs, err := s.lookupOpenNodeUIDs(ctx, artifactRef, setKeys(projectEdgeIDs), "code.Project")
	if err != nil {
		return err
	}
	packageUIDs, err := s.lookupOpenNodeUIDs(ctx, artifactRef, setKeys(packageEdgeIDs), "code.Package")
	if err != nil {
		return err
	}
	blockUIDs, err := s.lookupOpenNodeUIDs(ctx, artifactRef, setKeys(blockEdgeIDs), "code.Block")
	if err != nil {
		return err
	}

	for _, project := range batch.Projects {
		snapshot := effectiveSnapshotInterval(project.Snapshot, project.Version)
		definitionSnapshotStart, definitionSnapshotEnd := effectiveDefinitionSnapshotInterval(project.DefinitionSnapshotStart, project.DefinitionSnapshotEnd, project.DefinitionVersionStart, project.DefinitionVersionEnd)
		subject := blankFor(project.ID)
		writeType(builder, subject, "code.Project")
		writeString(builder, subject, "node_domain", "code")
		writeArtifactIdentity(builder, subject, project.ArtifactRef)
		writeString(builder, subject, "source_id", project.SourceID)
		writeString(builder, subject, "source_kind", string(project.SourceKind))
		writeString(builder, subject, "source_ref", sourceRefValue(project.SourceID, project.ArtifactRef.Branch))
		writeString(builder, subject, "artifact_kind", string(project.ArtifactKind))
		writeString(builder, subject, "language", string(project.Language))
		writeString(builder, subject, "code_unit_kind", string(project.CodeUnitKind))
		writeString(builder, subject, "id", project.ID)
		writeInt(builder, subject, "version_start", project.Version.Start)
		writeInt(builder, subject, "version_end", project.Version.End)
		writeString(builder, subject, "version_semver_str", project.VersionSemverStr)
		writeInt(builder, subject, "version_timestamp", project.VersionTimestamp)
		writeInt(builder, subject, "snapshot_start", snapshot.Start)
		writeInt(builder, subject, "snapshot_end", snapshot.End)
		writeInt(builder, subject, "introduced_version", project.IntroducedVersion)
		writeString(builder, subject, "introduced_commit", project.IntroducedCommit)
		writeInt(builder, subject, "definition_version_start", project.DefinitionVersionStart)
		writeInt(builder, subject, "definition_version_end", project.DefinitionVersionEnd)
		writeInt(builder, subject, "definition_snapshot_start", definitionSnapshotStart)
		writeInt(builder, subject, "definition_snapshot_end", definitionSnapshotEnd)
		writeString(builder, subject, "definition_commit_start", project.DefinitionCommitStart)
		writeString(builder, subject, "definition_commit_end", project.DefinitionCommitEnd)
		writeInt(builder, subject, "commit_timestamp_end", project.CommitTimestampEnd)
		writeString(builder, subject, "latest_commit", project.LatestCommit)
		writeCommitMembership(builder, subject, project.LatestCommit, project.CommitMembership)
		writeString(builder, subject, "run_id", project.RunID)
		writeStrings(builder, subject, "contains_ids", mergedStringSlices(project.ContainsIDs, containsIDsByParent[project.ID]))
		writeStrings(builder, subject, "summary_context_ids", project.SummaryContextIDs)
		writeStrings(builder, subject, "summary_child_context_ids", project.SummaryChildContextIDs)
		writeStrings(builder, subject, "summary_dep_project_ids", project.SummaryDepProjectIDs)
		writeStrings(builder, subject, "summary_dep_package_ids", project.SummaryDepPackageIDs)
		writeStrings(builder, subject, "summary_dep_stdlib_ids", project.SummaryDepStdlibIDs)
		writeStrings(builder, subject, "summary_dep_third_party_ids", project.SummaryDepThirdPartyIDs)
		writeString(builder, subject, "tail_symbol", firstNonEmpty(project.TailSymbol, core.TailSymbolForID(project.ID)))
		writeString(builder, subject, "go_version", project.GoVersion)
		writeString(builder, subject, "docstring", project.Docstring)
	}

	for _, pkg := range batch.Packages {
		snapshot := effectiveSnapshotInterval(pkg.Snapshot, pkg.Version)
		definitionSnapshotStart, definitionSnapshotEnd := effectiveDefinitionSnapshotInterval(pkg.DefinitionSnapshotStart, pkg.DefinitionSnapshotEnd, pkg.DefinitionVersionStart, pkg.DefinitionVersionEnd)
		subject := blankFor(pkg.ID)
		writeType(builder, subject, "code.Package")
		writeString(builder, subject, "node_domain", "code")
		writeArtifactIdentity(builder, subject, pkg.ArtifactRef)
		writeString(builder, subject, "source_id", pkg.SourceID)
		writeString(builder, subject, "source_kind", string(pkg.SourceKind))
		writeString(builder, subject, "source_ref", sourceRefValue(pkg.SourceID, pkg.ArtifactRef.Branch))
		writeString(builder, subject, "artifact_kind", string(pkg.ArtifactKind))
		writeString(builder, subject, "language", string(pkg.Language))
		writeString(builder, subject, "code_unit_kind", string(pkg.CodeUnitKind))
		writeString(builder, subject, "id", pkg.ID)
		writeString(builder, subject, "parent_id", pkg.ParentID)
		writeInt(builder, subject, "version_start", pkg.Version.Start)
		writeInt(builder, subject, "version_end", pkg.Version.End)
		writeString(builder, subject, "version_semver_str", pkg.VersionSemverStr)
		writeInt(builder, subject, "version_timestamp", pkg.VersionTimestamp)
		writeInt(builder, subject, "snapshot_start", snapshot.Start)
		writeInt(builder, subject, "snapshot_end", snapshot.End)
		writeInt(builder, subject, "introduced_version", pkg.IntroducedVersion)
		writeString(builder, subject, "introduced_commit", pkg.IntroducedCommit)
		writeInt(builder, subject, "definition_version_start", pkg.DefinitionVersionStart)
		writeInt(builder, subject, "definition_version_end", pkg.DefinitionVersionEnd)
		writeInt(builder, subject, "definition_snapshot_start", definitionSnapshotStart)
		writeInt(builder, subject, "definition_snapshot_end", definitionSnapshotEnd)
		writeString(builder, subject, "definition_commit_start", pkg.DefinitionCommitStart)
		writeString(builder, subject, "definition_commit_end", pkg.DefinitionCommitEnd)
		writeInt(builder, subject, "commit_timestamp_end", pkg.CommitTimestampEnd)
		writeString(builder, subject, "latest_commit", pkg.LatestCommit)
		writeCommitMembership(builder, subject, pkg.LatestCommit, pkg.CommitMembership)
		writeString(builder, subject, "run_id", pkg.RunID)
		writeBool(builder, subject, "internal", pkg.Internal)
		writeBool(builder, subject, "is_test", pkg.IsTest)
		writeStrings(builder, subject, "build_goos", pkg.Build.Goos)
		writeStrings(builder, subject, "build_goarch", pkg.Build.Goarch)
		writeStrings(builder, subject, "build_tags", pkg.Build.Tags)
		writeString(builder, subject, "tail_symbol", firstNonEmpty(pkg.TailSymbol, core.TailSymbolForID(pkg.ID)))
		writeString(builder, subject, "go_version", pkg.GoVersion)
		writeStrings(builder, subject, "contains_ids", mergedStringSlices(pkg.ContainsIDs, containsIDsByParent[pkg.ID]))
		writeStrings(builder, subject, "summary_context_ids", pkg.SummaryContextIDs)
		writeStrings(builder, subject, "summary_child_context_ids", pkg.SummaryChildContextIDs)
		writeStrings(builder, subject, "summary_dep_project_ids", pkg.SummaryDepProjectIDs)
		writeStrings(builder, subject, "summary_dep_package_ids", pkg.SummaryDepPackageIDs)
		writeStrings(builder, subject, "summary_dep_stdlib_ids", pkg.SummaryDepStdlibIDs)
		writeStrings(builder, subject, "summary_dep_third_party_ids", pkg.SummaryDepThirdPartyIDs)
		writeStrings(builder, subject, "deps_package", mergedStringSlices(pkg.DepsPackage, packageDepsBySource[pkg.ID]))
		if err := writeJSON(builder, subject, "deps_package_versions", mergedStringMaps(pkg.DepsPackageVersions, packageDepVersionsBySource[pkg.ID])); err != nil {
			return err
		}
		writeString(builder, subject, "docstring", pkg.Docstring)
	}

	for _, block := range batch.Blocks {
		snapshot := effectiveSnapshotInterval(block.Snapshot, block.Version)
		definitionSnapshotStart, definitionSnapshotEnd := effectiveDefinitionSnapshotInterval(block.DefinitionSnapshotStart, block.DefinitionSnapshotEnd, block.DefinitionVersionStart, block.DefinitionVersionEnd)
		subject := blankFor(block.ID)
		writeType(builder, subject, "code.Block")
		writeString(builder, subject, "node_domain", "code")
		writeArtifactIdentity(builder, subject, block.ArtifactRef)
		writeString(builder, subject, "source_id", block.SourceID)
		writeString(builder, subject, "source_kind", string(block.SourceKind))
		writeString(builder, subject, "source_ref", sourceRefValue(block.SourceID, block.ArtifactRef.Branch))
		writeString(builder, subject, "artifact_kind", string(block.ArtifactKind))
		writeString(builder, subject, "language", string(block.Language))
		writeString(builder, subject, "code_unit_kind", string(block.CodeUnitKind))
		writeString(builder, subject, "id", block.ID)
		writeString(builder, subject, "parent_id", block.ParentID)
		writeInt(builder, subject, "version_start", block.Version.Start)
		writeInt(builder, subject, "version_end", block.Version.End)
		writeString(builder, subject, "version_semver_str", block.VersionSemverStr)
		writeInt(builder, subject, "version_timestamp", block.VersionTimestamp)
		writeInt(builder, subject, "snapshot_start", snapshot.Start)
		writeInt(builder, subject, "snapshot_end", snapshot.End)
		writeInt(builder, subject, "introduced_version", block.IntroducedVersion)
		writeString(builder, subject, "introduced_commit", block.IntroducedCommit)
		writeInt(builder, subject, "definition_version_start", block.DefinitionVersionStart)
		writeInt(builder, subject, "definition_version_end", block.DefinitionVersionEnd)
		writeInt(builder, subject, "definition_snapshot_start", definitionSnapshotStart)
		writeInt(builder, subject, "definition_snapshot_end", definitionSnapshotEnd)
		writeString(builder, subject, "definition_commit_start", block.DefinitionCommitStart)
		writeString(builder, subject, "definition_commit_end", block.DefinitionCommitEnd)
		writeInt(builder, subject, "commit_timestamp_end", block.CommitTimestampEnd)
		writeString(builder, subject, "latest_commit", block.LatestCommit)
		writeCommitMembership(builder, subject, block.LatestCommit, block.CommitMembership)
		writeString(builder, subject, "run_id", block.RunID)
		writeString(builder, subject, "block_kind", string(block.Kind))
		writeString(builder, subject, "tail_symbol", firstNonEmpty(block.TailSymbol, core.TailSymbolForID(block.ID)))
		writeString(builder, subject, "visibility", string(block.Visibility))
		writeString(builder, subject, "file_path", block.FilePath)
		writeString(builder, subject, "receiver_type_id", block.ReceiverTypeID)
		writeStrings(builder, subject, "contains_ids", mergedStringSlices(block.ContainsIDs, containsIDsByParent[block.ID]))
		writeStrings(builder, subject, "summary_context_ids", block.SummaryContextIDs)
		writeStrings(builder, subject, "summary_child_context_ids", block.SummaryChildContextIDs)
		writeStrings(builder, subject, "summary_dep_project_ids", block.SummaryDepProjectIDs)
		writeStrings(builder, subject, "summary_dep_package_ids", block.SummaryDepPackageIDs)
		writeStrings(builder, subject, "summary_dep_stdlib_ids", block.SummaryDepStdlibIDs)
		writeStrings(builder, subject, "summary_dep_third_party_ids", block.SummaryDepThirdPartyIDs)
		writeStrings(builder, subject, "depends_on_ids", mergedStringSlices(block.DependsOnIDs, blockDepsBySource[block.ID]))
		writeString(builder, subject, "defines_value_of_id", firstNonEmpty(block.DefinesValueOfID, definesValueBySource[block.ID]))
		writeString(builder, subject, "content", block.Content)
		writeString(builder, subject, "docstring", block.Docstring)
		writeString(builder, subject, "go_version", block.GoVersion)
		writeBool(builder, subject, "internal", block.Internal)
		writeString(builder, subject, "scc_id", block.SCCID)
		writeInt(builder, subject, "scc_size", int64(block.SCCSize))
		writeInt(builder, subject, "level", int64(block.Level))
		writeStrings(builder, subject, "deps_project", mergedStringSlices(block.DepsProject, blockDepsBySource[block.ID]))
		writeStrings(builder, subject, "deps_third_party", block.DepsThirdParty)
		writeStrings(builder, subject, "deps_stdlib", block.DepsStdlib)
		if err := writeJSON(builder, subject, "deps_third_party_versions", block.DepsThirdPartyVersions); err != nil {
			return err
		}
		if err := writeJSON(builder, subject, "deps_stdlib_versions", block.DepsStdlibVersions); err != nil {
			return err
		}
		if err := writeJSON(builder, subject, "dependency_relations_project", block.DependencyRelationsProject); err != nil {
			return err
		}
		if err := writeJSON(builder, subject, "dependency_relations_third_party", block.DependencyRelationsThirdParty); err != nil {
			return err
		}
		if err := writeJSON(builder, subject, "dependency_relations_stdlib", block.DependencyRelationsStdlib); err != nil {
			return err
		}
		if err := writeJSON(builder, subject, "external_docs", block.ExternalDocs); err != nil {
			return err
		}
		writeBool(builder, subject, "is_test", block.IsTest)
		writeStrings(builder, subject, "build_goos", block.Build.Goos)
		writeStrings(builder, subject, "build_goarch", block.Build.Goarch)
		writeStrings(builder, subject, "build_tags", block.Build.Tags)
	}

	for _, edge := range batch.ContainsEdges {
		from, ok := resolveNodeSubject(edge.ParentID, idToBlank, projectUIDs, packageUIDs, blockUIDs)
		if !ok {
			return fmt.Errorf("missing parent node for contains edge: %s", edge.ParentID)
		}
		to, ok := resolveNodeSubject(edge.ChildID, idToBlank, packageUIDs, blockUIDs)
		if !ok {
			return fmt.Errorf("missing child node for contains edge: %s", edge.ChildID)
		}
		fmt.Fprintf(builder, "%s <code.contains> %s .\n", from, to)
	}

	for _, dep := range batch.BlockDependencies {
		from, ok := resolveNodeSubject(dep.FromID, idToBlank, blockUIDs)
		if !ok {
			return fmt.Errorf("missing source node for dependency edge: %s", dep.FromID)
		}
		to, ok := resolveNodeSubject(dep.ToID, idToBlank, blockUIDs)
		if !ok {
			return fmt.Errorf("missing target node for dependency edge: %s", dep.ToID)
		}
		facets := formatFacets(dep.Async, dep.Deferred, dep.Line, dep.Column)
		fmt.Fprintf(builder, "%s <code.depends_on> %s%s .\n", from, to, facets)
	}

	for _, edge := range batch.DefinesValueEdges {
		from, ok := resolveNodeSubject(edge.FromID, idToBlank, blockUIDs)
		if !ok {
			return fmt.Errorf("missing source node for defines_value_of edge: %s", edge.FromID)
		}
		to, ok := resolveNodeSubject(edge.ToID, idToBlank, blockUIDs)
		if !ok {
			return fmt.Errorf("missing target node for defines_value_of edge: %s", edge.ToID)
		}
		fmt.Fprintf(builder, "%s <code.defines_value_of> %s .\n", from, to)
	}

	packageSnapshots := packageVersionStarts(batch.Packages)
	existingPackageUIDs, err := s.lookupPackageUIDsForRequests(ctx, unresolvedPackageDependencyRequests(batch.PackageDependencies, packageSnapshots, idToBlank))
	if err != nil {
		return err
	}

	for _, dep := range batch.PackageDependencies {
		from, ok := idToBlank[dep.FromID]
		if !ok {
			return fmt.Errorf("missing source package for dependency edge: %s", dep.FromID)
		}
		to, ok := idToBlank[dep.ToID]
		if !ok {
			uid := existingPackageUIDs[packageDependencyRequestKey(dep.ToID, packageSnapshots[dep.FromID], "")]
			if uid == "" {
				continue
			}
			to = uidSubject(uid)
		}
		facets := formatPackageFacets(dep.ModuleVersion)
		fmt.Fprintf(builder, "%s <code.depends_on_package> %s%s .\n", from, to, facets)
	}

	nquads := strings.TrimSpace(builder.String())
	if nquads == "" {
		return nil
	}
	if err := client.MutateNQuads(ctx, nquads); err != nil {
		return fmt.Errorf("write structural batch: %w", err)
	}
	if err := s.materializeConsumerPackageDependencies(ctx, batch.Packages); err != nil {
		return err
	}
	if err := s.reconcilePackageDependencyHistory(ctx, batch.PackageDependencies); err != nil {
		return err
	}
	return nil
}

// TouchOpenStructuralMetadata updates commit metadata for live structural rows.
//
// When all ID slices are empty, the current open rows for the entire artifact branch are touched.
func (s *Storage) TouchOpenStructuralMetadata(ctx context.Context, repoRef core.ArtifactRef, latestCommit string, projectIDs []string, packageIDs []string, blockIDs []string) (int, int, int, error) {
	if s == nil {
		return 0, 0, 0, fmt.Errorf("storage is nil")
	}
	latestCommit = strings.TrimSpace(latestCommit)
	if latestCommit == "" {
		return 0, 0, 0, fmt.Errorf("latest commit is empty")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return 0, 0, 0, err
	}
	builder := &strings.Builder{}
	touchAll := len(sanitizeIDs(projectIDs))+len(sanitizeIDs(packageIDs))+len(sanitizeIDs(blockIDs)) == 0
	touch := func(ids []string, typeName string) (int, error) {
		uids, err := s.lookupTouchNodeUIDs(ctx, repoRef, ids, typeName, touchAll)
		if err != nil {
			return 0, err
		}
		if len(uids) == 0 {
			return 0, nil
		}
		ordered := make([]string, 0, len(uids))
		for id := range uids {
			ordered = append(ordered, id)
		}
		sort.Strings(ordered)
		for _, id := range ordered {
			subject := uidSubject(uids[id])
			writeString(builder, subject, "latest_commit", latestCommit)
			writeCommitMembership(builder, subject, latestCommit, nil)
			writeString(builder, subject, "tail_symbol", core.TailSymbolForID(id))
		}
		return len(ordered), nil
	}
	projectCount, err := touch(projectIDs, "code.Project")
	if err != nil {
		return 0, 0, 0, err
	}
	packageCount, err := touch(packageIDs, "code.Package")
	if err != nil {
		return 0, 0, 0, err
	}
	blockCount, err := touch(blockIDs, "code.Block")
	if err != nil {
		return 0, 0, 0, err
	}
	nquads := strings.TrimSpace(builder.String())
	if nquads == "" {
		return projectCount, packageCount, blockCount, nil
	}
	if err := client.MutateNQuads(ctx, nquads); err != nil {
		return 0, 0, 0, fmt.Errorf("touch open structural metadata: %w", err)
	}
	return projectCount, packageCount, blockCount, nil
}

// lookupTouchNodeUIDs resolves open row UIDs for one type and optionally widens to the entire open branch scope.
func (s *Storage) lookupTouchNodeUIDs(ctx context.Context, repoRef core.ArtifactRef, ids []string, typeName string, touchAll bool) (map[string]string, error) {
	ids = sanitizeIDs(ids)
	if len(ids) > 0 {
		return s.lookupOpenNodeUIDs(ctx, repoRef, ids, typeName)
	}
	if !touchAll {
		return map[string]string{}, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	queryFilter := joinFilterClauses(
		"type("+typeName+")",
		openSnapshotFilter(),
		artifactBranchFilter(repoRef),
	)
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s) {
			uid
			id
			snapshot_start
			version_start
		}
	}`, artifactRefValue(repoRef), queryFilter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return nil, fmt.Errorf("query open %s uids: %w", typeName, err)
	}
	var result struct {
		Q []struct {
			UID           string `json:"uid"`
			ID            string `json:"id"`
			SnapshotStart int64  `json:"snapshot_start"`
			VersionStart  int64  `json:"version_start"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("decode open %s uids: %w", typeName, err)
	}
	results := make(map[string]string, len(result.Q))
	versionStarts := make(map[string]int64, len(result.Q))
	for _, node := range result.Q {
		id := strings.TrimSpace(node.ID)
		uid := strings.TrimSpace(node.UID)
		if id == "" || uid == "" {
			continue
		}
		start := effectiveSnapshotStart(node.SnapshotStart, node.VersionStart)
		current, ok := versionStarts[id]
		if ok && start <= current {
			continue
		}
		versionStarts[id] = start
		results[id] = uid
	}
	return results, nil
}

// LoadOpenStructuralBatch returns the currently open structural rows and outgoing edges for the requested IDs.
func (s *Storage) LoadOpenStructuralBatch(ctx context.Context, repoRef core.ArtifactRef, blockIDs []string, packageIDs []string, projectIDs []string) (core.StructuralBatch, error) {
	if s == nil {
		return core.StructuralBatch{}, fmt.Errorf("storage is nil")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return core.StructuralBatch{}, err
	}
	batch := core.StructuralBatch{}
	if batch.Projects, err = s.loadOpenProjects(ctx, client, repoRef, projectIDs); err != nil {
		return core.StructuralBatch{}, err
	}
	if batch.Packages, err = s.loadOpenPackages(ctx, client, repoRef, packageIDs); err != nil {
		return core.StructuralBatch{}, err
	}
	var blockDeps []core.DependencyEdge
	var defines []core.DefinesValueEdge
	if batch.Blocks, blockDeps, defines, err = s.loadOpenBlocks(ctx, client, repoRef, blockIDs); err != nil {
		return core.StructuralBatch{}, err
	}
	batch.ContainsEdges = buildLogicalContainsEdges(batch.Projects, batch.Packages, batch.Blocks)
	batch.PackageDependencies = buildLogicalPackageDependencies(batch.Packages)
	batch.BlockDependencies = blockDeps
	batch.DefinesValueEdges = defines
	return batch, nil
}

// loadOpenProjects loads the current open project rows for the requested IDs.
func (s *Storage) loadOpenProjects(ctx context.Context, client *Client, repoRef core.ArtifactRef, ids []string) ([]core.Project, error) {
	ids = sanitizeIDs(ids)
	if len(ids) == 0 {
		return nil, nil
	}
	projects := make([]core.Project, 0, len(ids))
	for _, chunk := range chunkStrings(ids, 50) {
		queryFilter := joinFilterClauses("type(code.Project)", openSnapshotFilter(), artifactBranchFilter(repoRef), fmt.Sprintf("(%s)", buildIDFilter(chunk)))
		query := fmt.Sprintf(`{
			q(func: eq(artifact_ref, %q)) @filter(%s) {
				id
				tail_symbol
				go_version
				docstring
				commit_membership
				contains_ids
				summary_context_ids
				summary_child_context_ids
				summary_dep_project_ids
				summary_dep_package_ids
				summary_dep_stdlib_ids
				summary_dep_third_party_ids
				code.contains { id }
			}
		}`, artifactRefValue(repoRef), queryFilter)
		raw, err := client.Query(ctx, query)
		if err != nil {
			return nil, fmt.Errorf("query open projects: %w", err)
		}
		var result struct {
			Q []struct {
				ID                      string      `json:"id"`
				TailSymbol              string      `json:"tail_symbol"`
				GoVersion               string      `json:"go_version"`
				Docstring               string      `json:"docstring"`
				CommitMembership        []string    `json:"commit_membership"`
				ContainsIDs             []string    `json:"contains_ids"`
				SummaryContextIDs       []string    `json:"summary_context_ids"`
				SummaryChildContextIDs  []string    `json:"summary_child_context_ids"`
				SummaryDepProjectIDs    []string    `json:"summary_dep_project_ids"`
				SummaryDepPackageIDs    []string    `json:"summary_dep_package_ids"`
				SummaryDepStdlibIDs     []string    `json:"summary_dep_stdlib_ids"`
				SummaryDepThirdPartyIDs []string    `json:"summary_dep_third_party_ids"`
				Contains                []edgeIDRef `json:"code.contains"`
			} `json:"q"`
		}
		if err := json.Unmarshal(raw, &result); err != nil {
			return nil, fmt.Errorf("decode open projects: %w", err)
		}
		for _, project := range result.Q {
			projects = append(projects, core.Project{
				ID:                      project.ID,
				TailSymbol:              firstNonEmpty(project.TailSymbol, core.TailSymbolForID(project.ID)),
				GoVersion:               project.GoVersion,
				Docstring:               project.Docstring,
				CommitMembership:        project.CommitMembership,
				ContainsIDs:             preferredLogicalIDs(project.ContainsIDs, edgeRefIDs(project.Contains)),
				SummaryContextIDs:       project.SummaryContextIDs,
				SummaryChildContextIDs:  project.SummaryChildContextIDs,
				SummaryDepProjectIDs:    project.SummaryDepProjectIDs,
				SummaryDepPackageIDs:    project.SummaryDepPackageIDs,
				SummaryDepStdlibIDs:     project.SummaryDepStdlibIDs,
				SummaryDepThirdPartyIDs: project.SummaryDepThirdPartyIDs,
			})
		}
	}
	return projects, nil
}

// loadOpenPackages loads the current open package rows and logical package dependencies for the requested IDs.
func (s *Storage) loadOpenPackages(ctx context.Context, client *Client, repoRef core.ArtifactRef, ids []string) ([]core.Package, error) {
	ids = sanitizeIDs(ids)
	if len(ids) == 0 {
		return nil, nil
	}
	packages := make([]core.Package, 0, len(ids))
	for _, chunk := range chunkStrings(ids, 50) {
		queryFilter := joinFilterClauses("type(code.Package)", openSnapshotFilter(), artifactBranchFilter(repoRef), fmt.Sprintf("(%s)", buildIDFilter(chunk)))
		query := fmt.Sprintf(`{
			q(func: eq(artifact_ref, %q)) @filter(%s) {
				id
				parent_id
				tail_symbol
				internal
				is_test
				go_version
				build_goos
				build_goarch
				build_tags
				docstring
				commit_membership
				contains_ids
				summary_context_ids
				summary_child_context_ids
				summary_dep_project_ids
				summary_dep_package_ids
				summary_dep_stdlib_ids
				summary_dep_third_party_ids
				deps_package
				deps_package_versions
				code.contains { id }
				code.depends_on_package @facets(module_version) { id }
			}
		}`, artifactRefValue(repoRef), queryFilter)
		raw, err := client.Query(ctx, query)
		if err != nil {
			return nil, fmt.Errorf("query open packages: %w", err)
		}
		var result struct {
			Q []struct {
				ID                      string               `json:"id"`
				ParentID                string               `json:"parent_id"`
				TailSymbol              string               `json:"tail_symbol"`
				Internal                bool                 `json:"internal"`
				IsTest                  bool                 `json:"is_test"`
				GoVersion               string               `json:"go_version"`
				BuildGoos               []string             `json:"build_goos"`
				BuildGoarch             []string             `json:"build_goarch"`
				BuildTags               []string             `json:"build_tags"`
				Docstring               string               `json:"docstring"`
				CommitMembership        []string             `json:"commit_membership"`
				ContainsIDs             []string             `json:"contains_ids"`
				SummaryContextIDs       []string             `json:"summary_context_ids"`
				SummaryChildContextIDs  []string             `json:"summary_child_context_ids"`
				SummaryDepProjectIDs    []string             `json:"summary_dep_project_ids"`
				SummaryDepPackageIDs    []string             `json:"summary_dep_package_ids"`
				SummaryDepStdlibIDs     []string             `json:"summary_dep_stdlib_ids"`
				SummaryDepThirdPartyIDs []string             `json:"summary_dep_third_party_ids"`
				DepsPackage             []string             `json:"deps_package"`
				DepsPackageVersions     string               `json:"deps_package_versions"`
				Contains                []edgeIDRef          `json:"code.contains"`
				DependsOnPackage        []packageDepFacetRef `json:"code.depends_on_package"`
			} `json:"q"`
		}
		if err := json.Unmarshal(raw, &result); err != nil {
			return nil, fmt.Errorf("decode open packages: %w", err)
		}
		for _, pkg := range result.Q {
			packageVersions, err := parseStringMapJSON(pkg.DepsPackageVersions)
			if err != nil {
				return nil, fmt.Errorf("parse open package dependency versions: %w", err)
			}
			rawPackageVersions := packageDependencyVersionMap(pkg.DependsOnPackage)
			packages = append(packages, core.Package{
				ID:       pkg.ID,
				ParentID: pkg.ParentID,
				Build: core.BuildLabels{
					Goos:   pkg.BuildGoos,
					Goarch: pkg.BuildGoarch,
					Tags:   pkg.BuildTags,
				},
				TailSymbol:              firstNonEmpty(pkg.TailSymbol, core.TailSymbolForID(pkg.ID)),
				GoVersion:               pkg.GoVersion,
				Internal:                pkg.Internal,
				IsTest:                  pkg.IsTest,
				ContainsIDs:             preferredLogicalIDs(pkg.ContainsIDs, edgeRefIDs(pkg.Contains)),
				SummaryContextIDs:       pkg.SummaryContextIDs,
				SummaryChildContextIDs:  pkg.SummaryChildContextIDs,
				SummaryDepProjectIDs:    pkg.SummaryDepProjectIDs,
				SummaryDepPackageIDs:    pkg.SummaryDepPackageIDs,
				SummaryDepStdlibIDs:     pkg.SummaryDepStdlibIDs,
				SummaryDepThirdPartyIDs: pkg.SummaryDepThirdPartyIDs,
				DepsPackage:             preferredLogicalIDs(pkg.DepsPackage, sortedStringMapKeys(rawPackageVersions)),
				DepsPackageVersions:     preferredStringMap(packageVersions, rawPackageVersions),
				Docstring:               pkg.Docstring,
				CommitMembership:        pkg.CommitMembership,
			})
		}
	}
	return packages, nil
}

// loadOpenBlocks loads the current open block rows for the requested IDs plus their structural edges.
func (s *Storage) loadOpenBlocks(ctx context.Context, client *Client, repoRef core.ArtifactRef, ids []string) ([]core.Block, []core.DependencyEdge, []core.DefinesValueEdge, error) {
	ids = sanitizeIDs(ids)
	if len(ids) == 0 {
		return nil, nil, nil, nil
	}
	blocks := make([]core.Block, 0, len(ids))
	blockDeps := make([]core.DependencyEdge, 0)
	defines := make([]core.DefinesValueEdge, 0)
	for _, chunk := range chunkStrings(ids, 50) {
		queryFilter := joinFilterClauses("type(code.Block)", openSnapshotFilter(), artifactBranchFilter(repoRef), fmt.Sprintf("(%s)", buildIDFilter(chunk)))
		query := fmt.Sprintf(`{
			q(func: eq(artifact_ref, %q)) @filter(%s) {
				id
				parent_id
				block_kind
				tail_symbol
				visibility
				file_path
				receiver_type_id
				contains_ids
				summary_context_ids
				summary_child_context_ids
				summary_dep_project_ids
				summary_dep_package_ids
				summary_dep_stdlib_ids
				summary_dep_third_party_ids
				depends_on_ids
				defines_value_of_id
				internal
				scc_id
				scc_size
				level
				go_version
				deps_project
				deps_third_party
				deps_stdlib
				deps_third_party_versions
				deps_stdlib_versions
				dependency_relations_project
				dependency_relations_third_party
				dependency_relations_stdlib
				build_goos
				build_goarch
				build_tags
				is_test
				commit_membership
				content
				docstring
				external_docs
				code.contains { id }
				code.depends_on @facets(async, deferred, line, col) { id }
				code.defines_value_of { id }
			}
		}`, artifactRefValue(repoRef), queryFilter)
		raw, err := client.Query(ctx, query)
		if err != nil {
			return nil, nil, nil, fmt.Errorf("query open blocks: %w", err)
		}
		var result struct {
			Q []struct {
				ID                            string               `json:"id"`
				ParentID                      string               `json:"parent_id"`
				BlockKind                     string               `json:"block_kind"`
				TailSymbol                    string               `json:"tail_symbol"`
				Visibility                    string               `json:"visibility"`
				FilePath                      string               `json:"file_path"`
				ReceiverTypeID                string               `json:"receiver_type_id"`
				ContainsIDs                   []string             `json:"contains_ids"`
				SummaryContextIDs             []string             `json:"summary_context_ids"`
				SummaryChildContextIDs        []string             `json:"summary_child_context_ids"`
				SummaryDepProjectIDs          []string             `json:"summary_dep_project_ids"`
				SummaryDepPackageIDs          []string             `json:"summary_dep_package_ids"`
				SummaryDepStdlibIDs           []string             `json:"summary_dep_stdlib_ids"`
				SummaryDepThirdPartyIDs       []string             `json:"summary_dep_third_party_ids"`
				DependsOnIDs                  []string             `json:"depends_on_ids"`
				DefinesValueOfID              string               `json:"defines_value_of_id"`
				Internal                      bool                 `json:"internal"`
				SCCID                         string               `json:"scc_id"`
				SCCSize                       int                  `json:"scc_size"`
				Level                         int                  `json:"level"`
				GoVersion                     string               `json:"go_version"`
				DepsProject                   []string             `json:"deps_project"`
				DepsThirdParty                []string             `json:"deps_third_party"`
				DepsStdlib                    []string             `json:"deps_stdlib"`
				DepsThirdPartyVersions        string               `json:"deps_third_party_versions"`
				DepsStdlibVersions            string               `json:"deps_stdlib_versions"`
				DependencyRelationsProject    string               `json:"dependency_relations_project"`
				DependencyRelationsThirdParty string               `json:"dependency_relations_third_party"`
				DependencyRelationsStdlib     string               `json:"dependency_relations_stdlib"`
				BuildGoos                     []string             `json:"build_goos"`
				BuildGoarch                   []string             `json:"build_goarch"`
				BuildTags                     []string             `json:"build_tags"`
				IsTest                        bool                 `json:"is_test"`
				CommitMembership              []string             `json:"commit_membership"`
				Content                       string               `json:"content"`
				Docstring                     string               `json:"docstring"`
				ExternalDocs                  string               `json:"external_docs"`
				Contains                      []edgeIDRef          `json:"code.contains"`
				DependsOn                     []dependencyFacetRef `json:"code.depends_on"`
				DefinesValueOf                []edgeIDRef          `json:"code.defines_value_of"`
			} `json:"q"`
		}
		if err := json.Unmarshal(raw, &result); err != nil {
			return nil, nil, nil, fmt.Errorf("decode open blocks: %w", err)
		}
		for _, block := range result.Q {
			thirdPartyVersions, err := parseStringMapJSON(block.DepsThirdPartyVersions)
			if err != nil {
				return nil, nil, nil, fmt.Errorf("parse open block third-party versions: %w", err)
			}
			stdlibVersions, err := parseStringMapJSON(block.DepsStdlibVersions)
			if err != nil {
				return nil, nil, nil, fmt.Errorf("parse open block stdlib versions: %w", err)
			}
			projectRelations, err := parseDependencyRelationMapJSON(block.DependencyRelationsProject)
			if err != nil {
				return nil, nil, nil, fmt.Errorf("parse open block project relations: %w", err)
			}
			thirdPartyRelations, err := parseDependencyRelationMapJSON(block.DependencyRelationsThirdParty)
			if err != nil {
				return nil, nil, nil, fmt.Errorf("parse open block third-party relations: %w", err)
			}
			stdlibRelations, err := parseDependencyRelationMapJSON(block.DependencyRelationsStdlib)
			if err != nil {
				return nil, nil, nil, fmt.Errorf("parse open block stdlib relations: %w", err)
			}
			externalDocs, err := parseStringMapJSON(block.ExternalDocs)
			if err != nil {
				return nil, nil, nil, fmt.Errorf("parse open block external docs: %w", err)
			}
			dependsOnIDs := preferredLogicalIDs(block.DependsOnIDs, dependencyEdgeRefIDs(block.DependsOn))
			definesValueOfID := firstNonEmpty(block.DefinesValueOfID, firstEdgeRefID(block.DefinesValueOf))
			blockDeps = append(blockDeps, mergeDependencyEdges(block.ID, dependsOnIDs, block.DependsOn)...)
			defines = append(defines, mergeDefinesValueEdges(block.ID, definesValueOfID, block.DefinesValueOf)...)
			blocks = append(blocks, core.Block{
				ID:                            block.ID,
				ParentID:                      block.ParentID,
				Kind:                          core.BlockKind(block.BlockKind),
				TailSymbol:                    firstNonEmpty(block.TailSymbol, core.TailSymbolForID(block.ID)),
				Visibility:                    core.Visibility(block.Visibility),
				FilePath:                      block.FilePath,
				ReceiverTypeID:                block.ReceiverTypeID,
				ContainsIDs:                   preferredLogicalIDs(block.ContainsIDs, edgeRefIDs(block.Contains)),
				SummaryContextIDs:             block.SummaryContextIDs,
				SummaryChildContextIDs:        block.SummaryChildContextIDs,
				SummaryDepProjectIDs:          block.SummaryDepProjectIDs,
				SummaryDepPackageIDs:          block.SummaryDepPackageIDs,
				SummaryDepStdlibIDs:           block.SummaryDepStdlibIDs,
				SummaryDepThirdPartyIDs:       block.SummaryDepThirdPartyIDs,
				DependsOnIDs:                  dependsOnIDs,
				DefinesValueOfID:              definesValueOfID,
				Internal:                      block.Internal,
				SCCID:                         block.SCCID,
				SCCSize:                       block.SCCSize,
				Level:                         block.Level,
				GoVersion:                     block.GoVersion,
				DepsProject:                   block.DepsProject,
				DepsThirdParty:                block.DepsThirdParty,
				DepsStdlib:                    block.DepsStdlib,
				DepsThirdPartyVersions:        thirdPartyVersions,
				DepsStdlibVersions:            stdlibVersions,
				DependencyRelationsProject:    projectRelations,
				DependencyRelationsThirdParty: thirdPartyRelations,
				DependencyRelationsStdlib:     stdlibRelations,
				CommitMembership:              block.CommitMembership,
				Build: core.BuildLabels{
					Goos:   block.BuildGoos,
					Goarch: block.BuildGoarch,
					Tags:   block.BuildTags,
				},
				IsTest:       block.IsTest,
				Content:      block.Content,
				Docstring:    block.Docstring,
				ExternalDocs: externalDocs,
			})
		}
	}
	return blocks, blockDeps, defines, nil
}

// preferredLogicalIDs prefers the migrated scalar relationship slice and falls back to legacy raw edge IDs when needed.
func preferredLogicalIDs(primary []string, fallback []string) []string {
	if len(primary) > 0 {
		return uniqueSortedStrings(primary)
	}
	return uniqueSortedStrings(fallback)
}

// preferredStringMap prefers the migrated scalar JSON map and falls back to the legacy facet-derived map when needed.
func preferredStringMap(primary map[string]string, fallback map[string]string) map[string]string {
	if len(primary) > 0 {
		return primary
	}
	if len(fallback) == 0 {
		return nil
	}
	return cloneStringMap(fallback)
}

// edgeRefIDs extracts stable logical IDs from raw edge refs.
func edgeRefIDs(edges []edgeIDRef) []string {
	ids := make([]string, 0, len(edges))
	for _, edge := range edges {
		if id := strings.TrimSpace(edge.ID); id != "" {
			ids = append(ids, id)
		}
	}
	return uniqueSortedStrings(ids)
}

// dependencyEdgeRefIDs extracts stable logical IDs from raw dependency edge refs.
func dependencyEdgeRefIDs(edges []dependencyFacetRef) []string {
	ids := make([]string, 0, len(edges))
	for _, edge := range edges {
		if id := strings.TrimSpace(edge.ID); id != "" {
			ids = append(ids, id)
		}
	}
	return uniqueSortedStrings(ids)
}

// firstEdgeRefID returns the first non-empty logical ID from a raw edge slice.
func firstEdgeRefID(edges []edgeIDRef) string {
	for _, edge := range edges {
		if id := strings.TrimSpace(edge.ID); id != "" {
			return id
		}
	}
	return ""
}

// packageDependencyVersionMap rebuilds package dependency versions from legacy edge facets.
func packageDependencyVersionMap(edges []packageDepFacetRef) map[string]string {
	if len(edges) == 0 {
		return nil
	}
	versions := make(map[string]string, len(edges))
	for _, edge := range edges {
		id := strings.TrimSpace(edge.ID)
		if id == "" {
			continue
		}
		versions[id] = strings.TrimSpace(edge.ModuleVersion)
	}
	if len(versions) == 0 {
		return nil
	}
	return versions
}

// buildLogicalContainsEdges reconstructs containment from stored source-owned contains IDs.
func buildLogicalContainsEdges(projects []core.Project, packages []core.Package, blocks []core.Block) []core.ContainsEdge {
	edges := make([]core.ContainsEdge, 0)
	appendEdges := func(parentID string, childIDs []string) {
		parentID = strings.TrimSpace(parentID)
		if parentID == "" {
			return
		}
		for _, childID := range uniqueSortedStrings(childIDs) {
			childID = strings.TrimSpace(childID)
			if childID == "" {
				continue
			}
			edges = append(edges, core.ContainsEdge{ParentID: parentID, ChildID: childID})
		}
	}
	for _, project := range projects {
		appendEdges(project.ID, project.ContainsIDs)
	}
	for _, pkg := range packages {
		appendEdges(pkg.ID, pkg.ContainsIDs)
	}
	for _, block := range blocks {
		appendEdges(block.ID, block.ContainsIDs)
	}
	return edges
}

// buildLogicalPackageDependencies rebuilds package dependency edges from stored scalar dependency fields.
func buildLogicalPackageDependencies(packages []core.Package) []core.PackageDependencyEdge {
	edges := make([]core.PackageDependencyEdge, 0)
	for _, pkg := range packages {
		for _, depID := range uniqueSortedStrings(pkg.DepsPackage) {
			edges = append(edges, core.PackageDependencyEdge{
				FromID:        pkg.ID,
				ToID:          depID,
				ModuleVersion: strings.TrimSpace(pkg.DepsPackageVersions[depID]),
			})
		}
	}
	return edges
}

// mergeDependencyEdges prefers raw dependency edges with facet data and falls back to scalar IDs when necessary.
func mergeDependencyEdges(sourceID string, scalarIDs []string, rawEdges []dependencyFacetRef) []core.DependencyEdge {
	if len(rawEdges) > 0 {
		edges := make([]core.DependencyEdge, 0, len(rawEdges))
		for _, edge := range rawEdges {
			targetID := strings.TrimSpace(edge.ID)
			if targetID == "" {
				continue
			}
			edges = append(edges, core.DependencyEdge{
				FromID:   sourceID,
				ToID:     targetID,
				Async:    edge.Async,
				Deferred: edge.Deferred,
				Line:     edge.Line,
				Column:   edge.Column,
			})
		}
		return edges
	}
	edges := make([]core.DependencyEdge, 0, len(scalarIDs))
	for _, depID := range uniqueSortedStrings(scalarIDs) {
		edges = append(edges, core.DependencyEdge{FromID: sourceID, ToID: depID})
	}
	return edges
}

// mergeDefinesValueEdges prefers raw define-value edges and falls back to the scalar target when needed.
func mergeDefinesValueEdges(sourceID string, scalarID string, rawEdges []edgeIDRef) []core.DefinesValueEdge {
	if len(rawEdges) > 0 {
		edges := make([]core.DefinesValueEdge, 0, len(rawEdges))
		for _, edge := range rawEdges {
			targetID := strings.TrimSpace(edge.ID)
			if targetID == "" {
				continue
			}
			edges = append(edges, core.DefinesValueEdge{FromID: sourceID, ToID: targetID})
		}
		return edges
	}
	scalarID = strings.TrimSpace(scalarID)
	if scalarID == "" {
		return nil
	}
	return []core.DefinesValueEdge{{FromID: sourceID, ToID: scalarID}}
}

// parseStringMapJSON decodes a string-valued JSON object into a Go string map.
func parseStringMapJSON(raw string) (map[string]string, error) {
	if strings.TrimSpace(raw) == "" {
		return nil, nil
	}
	values := make(map[string]string)
	if err := json.Unmarshal([]byte(raw), &values); err != nil {
		return nil, err
	}
	return values, nil
}

// parseDependencyRelationMapJSON decodes a string-valued JSON dependency relation map.
func parseDependencyRelationMapJSON(raw string) (map[string][]core.DependencyRelation, error) {
	if strings.TrimSpace(raw) == "" {
		return nil, nil
	}
	values := make(map[string][]core.DependencyRelation)
	if err := json.Unmarshal([]byte(raw), &values); err != nil {
		return nil, err
	}
	return values, nil
}

// lookupOpenNodeUIDs fetches open node UIDs keyed by ID for a snapshot-aware type lookup.
func (s *Storage) lookupOpenNodeUIDs(ctx context.Context, repoRef core.ArtifactRef, ids []string, typeName string) (map[string]string, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	ids = sanitizeIDs(ids)
	if len(ids) == 0 {
		return map[string]string{}, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	results := make(map[string]string)
	versionStarts := make(map[string]int64)
	for _, chunk := range chunkStrings(ids, 50) {
		filter := buildIDFilter(chunk)
		queryFilter := joinFilterClauses(
			"type("+typeName+")",
			openSnapshotFilter(),
			artifactBranchFilter(repoRef),
			fmt.Sprintf("(%s)", filter),
		)
		query := fmt.Sprintf(`{
			q(func: eq(artifact_ref, %q)) @filter(%s) {
				uid
				id
				snapshot_start
				version_start
			}
		}`, artifactRefValue(repoRef), queryFilter)
		raw, err := client.Query(ctx, query)
		if err != nil {
			return nil, fmt.Errorf("query open %s uids: %w", typeName, err)
		}
		var result struct {
			Q []struct {
				UID           string `json:"uid"`
				ID            string `json:"id"`
				SnapshotStart int64  `json:"snapshot_start"`
				VersionStart  int64  `json:"version_start"`
			} `json:"q"`
		}
		if err := json.Unmarshal(raw, &result); err != nil {
			return nil, fmt.Errorf("decode open %s uids: %w", typeName, err)
		}
		for _, node := range result.Q {
			id := strings.TrimSpace(node.ID)
			uid := strings.TrimSpace(node.UID)
			if id == "" || uid == "" {
				continue
			}
			start := effectiveSnapshotStart(node.SnapshotStart, node.VersionStart)
			current, ok := versionStarts[id]
			if ok && start <= current {
				continue
			}
			versionStarts[id] = start
			results[id] = uid
		}
	}
	return results, nil
}

// resolveNodeSubject returns the Dgraph subject for an ID from the current batch or open snapshot rows.
func resolveNodeSubject(id string, idToBlank map[string]string, fallbackUIDMaps ...map[string]string) (string, bool) {
	id = strings.TrimSpace(id)
	if id == "" {
		return "", false
	}
	if subject, ok := idToBlank[id]; ok {
		return subject, true
	}
	for _, fallbackUIDs := range fallbackUIDMaps {
		if fallbackUIDs == nil {
			continue
		}
		if uid := strings.TrimSpace(fallbackUIDs[id]); uid != "" {
			return uidSubject(uid), true
		}
	}
	return "", false
}

// batchArtifactRef returns the shared artifact ref for a structural batch.
func batchArtifactRef(batch core.StructuralBatch) (core.ArtifactRef, bool) {
	for _, project := range batch.Projects {
		if project.ArtifactRef.ArtifactID != "" {
			return project.ArtifactRef, true
		}
	}
	for _, pkg := range batch.Packages {
		if pkg.ArtifactRef.ArtifactID != "" {
			return pkg.ArtifactRef, true
		}
	}
	for _, block := range batch.Blocks {
		if block.ArtifactRef.ArtifactID != "" {
			return block.ArtifactRef, true
		}
	}
	return core.ArtifactRef{}, false
}

// packageVersionStarts returns package snapshot starts keyed by package ID.
func packageVersionStarts(packages []core.Package) map[string]int64 {
	starts := make(map[string]int64, len(packages))
	for _, pkg := range packages {
		id := strings.TrimSpace(pkg.ID)
		if id == "" {
			continue
		}
		starts[id] = effectiveSnapshotStart(pkg.Snapshot.Start, pkg.Version.Start)
	}
	return starts
}

// packageDependencyRequest captures one provider package lookup scoped to a snapshot.
type packageDependencyRequest struct {
	ID          string
	Snapshot    int64
	ArtifactRef string
}

// packageDependencyCandidate captures one package row candidate for dependency resolution.
type packageDependencyCandidate struct {
	UID          string
	ID           string
	ArtifactRef  string
	VersionStart int64
	VersionEnd   int64
}

// unresolvedPackageDependencyRequests returns snapshot-aware dependency requests for targets not present in the current batch.
func unresolvedPackageDependencyRequests(edges []core.PackageDependencyEdge, packageSnapshots map[string]int64, idToBlank map[string]string) []packageDependencyRequest {
	if len(edges) == 0 {
		return nil
	}
	requests := make([]packageDependencyRequest, 0, len(edges))
	seen := make(map[string]struct{}, len(edges))
	for _, edge := range edges {
		id := strings.TrimSpace(edge.ToID)
		if id == "" {
			continue
		}
		if _, ok := idToBlank[id]; ok {
			continue
		}
		snapshot := packageSnapshots[strings.TrimSpace(edge.FromID)]
		if snapshot <= 0 {
			continue
		}
		key := packageDependencyRequestKey(id, snapshot, "")
		if _, ok := seen[key]; ok {
			continue
		}
		seen[key] = struct{}{}
		requests = append(requests, packageDependencyRequest{ID: id, Snapshot: snapshot})
	}
	return requests
}

// packageDependencyRequestKey returns a stable key for one dependency-resolution request.
func packageDependencyRequestKey(id string, snapshot int64, artifactRef string) string {
	return strings.TrimSpace(id) + "|" + strconv.FormatInt(snapshot, 10) + "|" + strings.TrimSpace(artifactRef)
}

// logicalPackageDependency captures one logical consumer/provider import-path pair.
type logicalPackageDependency struct {
	ConsumerID string
	ProviderID string
}

// packageDependencyPairs trims and deduplicates consumer/provider dependency pairs.
func packageDependencyPairs(edges []core.PackageDependencyEdge) []logicalPackageDependency {
	if len(edges) == 0 {
		return nil
	}
	pairs := make([]logicalPackageDependency, 0, len(edges))
	seen := make(map[string]struct{}, len(edges))
	for _, edge := range edges {
		consumerID := strings.TrimSpace(edge.FromID)
		providerID := strings.TrimSpace(edge.ToID)
		if consumerID == "" || providerID == "" {
			continue
		}
		key := consumerID + "->" + providerID
		if _, ok := seen[key]; ok {
			continue
		}
		seen[key] = struct{}{}
		pairs = append(pairs, logicalPackageDependency{
			ConsumerID: consumerID,
			ProviderID: providerID,
		})
	}
	return pairs
}

// materializeConsumerPackageDependencies links consumer packages to provider packages across matching snapshot intervals.
func (s *Storage) materializeConsumerPackageDependencies(ctx context.Context, providers []core.Package) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	requests := providerPackageRequests(providers)
	if len(requests) == 0 {
		return nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	providerUIDs, err := s.lookupPackageUIDsForRequests(ctx, requests)
	if err != nil {
		return err
	}
	if len(providerUIDs) == 0 {
		return nil
	}

	seenDeletes := make(map[string]struct{})
	seenSets := make(map[string]struct{})
	deleteBuilder := &strings.Builder{}
	setBuilder := &strings.Builder{}
	for _, provider := range requests {
		providerUID := strings.TrimSpace(providerUIDs[packageDependencyRequestKey(provider.ID, provider.Snapshot, provider.ArtifactRef)])
		if providerUID == "" {
			continue
		}
		consumers, err := s.lookupConsumerPackagesForProviderSnapshot(ctx, provider.ID, provider.Snapshot)
		if err != nil {
			return err
		}
		for _, consumer := range consumers {
			consumerUID := strings.TrimSpace(consumer.UID)
			consumerID := strings.TrimSpace(consumer.ID)
			if consumerUID == "" || consumerID == "" || consumerID == strings.TrimSpace(provider.ID) {
				continue
			}
			targets, err := s.lookupPackageDependencyTargets(ctx, consumerUID, provider.ID)
			if err != nil {
				return err
			}
			hasResolvedTarget := false
			for _, target := range targets {
				if target.UID == providerUID {
					hasResolvedTarget = true
					continue
				}
				key := consumerUID + "->" + target.UID
				if _, ok := seenDeletes[key]; ok {
					continue
				}
				seenDeletes[key] = struct{}{}
				fmt.Fprintf(deleteBuilder, "<%s> <code.depends_on_package> <%s> .\n", consumerUID, target.UID)
			}
			if hasResolvedTarget {
				continue
			}
			key := consumerUID + "->" + providerUID
			if _, ok := seenSets[key]; ok {
				continue
			}
			seenSets[key] = struct{}{}
			fmt.Fprintf(setBuilder, "<%s> <code.depends_on_package> <%s> .\n", consumerUID, providerUID)
		}
	}
	deleteNQuads := strings.TrimSpace(deleteBuilder.String())
	if deleteNQuads != "" {
		if err := client.DeleteNQuads(ctx, deleteNQuads); err != nil {
			return fmt.Errorf("delete deferred stale package dependencies: %w", err)
		}
	}
	setNQuads := strings.TrimSpace(setBuilder.String())
	if setNQuads == "" {
		return nil
	}
	if err := client.MutateNQuads(ctx, setNQuads); err != nil {
		return fmt.Errorf("write deferred package dependencies: %w", err)
	}
	return nil
}

// lookupConsumerPackagesForProviderSnapshot returns consumer package rows that should target the provider import path at one snapshot.
func (s *Storage) lookupConsumerPackagesForProviderSnapshot(ctx context.Context, providerID string, snapshot int64) ([]packageDependencyCandidate, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	providerID = strings.TrimSpace(providerID)
	if providerID == "" || snapshot <= 0 {
		return nil, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	query := fmt.Sprintf(
		`{
		blocks(func: type(code.Block)) @filter(eq(deps_third_party, %q)) {
			consumers: ~code.contains @filter(%s) {
				uid
				id
				artifact_ref
				snapshot_start
				snapshot_end
				version_start
				version_end
			}
		}
		packages(func: type(code.Package)) @filter(%s) {
			uid
			id
			artifact_ref
			snapshot_start
			snapshot_end
			version_start
			version_end
			existing: code.depends_on_package @filter(type(code.Package) AND eq(id, %q)) {
				uid
			}
		}
	}`,
		providerID,
		joinFilterClauses(
			"type(code.Package)",
			snapshotAtFilter(snapshot),
		),
		joinFilterClauses(
			"type(code.Package)",
			snapshotAtFilter(snapshot),
		),
		providerID,
	)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return nil, fmt.Errorf("query consumer package dependencies: %w", err)
	}
	var result struct {
		Blocks []struct {
			Consumers []struct {
				UID           string `json:"uid"`
				ID            string `json:"id"`
				ArtifactRef   string `json:"artifact_ref"`
				SnapshotStart int64  `json:"snapshot_start"`
				SnapshotEnd   int64  `json:"snapshot_end"`
				VersionStart  int64  `json:"version_start"`
				VersionEnd    int64  `json:"version_end"`
			} `json:"consumers"`
		} `json:"blocks"`
		Packages []struct {
			UID           string `json:"uid"`
			ID            string `json:"id"`
			ArtifactRef   string `json:"artifact_ref"`
			SnapshotStart int64  `json:"snapshot_start"`
			SnapshotEnd   int64  `json:"snapshot_end"`
			VersionStart  int64  `json:"version_start"`
			VersionEnd    int64  `json:"version_end"`
			Existing      []struct {
				UID string `json:"uid"`
			} `json:"existing"`
		} `json:"packages"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("decode consumer package dependencies: %w", err)
	}
	seen := make(map[string]packageDependencyCandidate)
	for _, block := range result.Blocks {
		for _, consumer := range block.Consumers {
			consumerUID := strings.TrimSpace(consumer.UID)
			if consumerUID == "" {
				continue
			}
			seen[consumerUID] = packageDependencyCandidate{
				UID:          consumerUID,
				ID:           consumer.ID,
				ArtifactRef:  consumer.ArtifactRef,
				VersionStart: effectiveSnapshotStart(consumer.SnapshotStart, consumer.VersionStart),
				VersionEnd:   effectiveSnapshotEnd(consumer.SnapshotEnd, consumer.VersionEnd),
			}
		}
	}
	for _, pkg := range result.Packages {
		if len(pkg.Existing) == 0 {
			continue
		}
		consumerUID := strings.TrimSpace(pkg.UID)
		if consumerUID == "" {
			continue
		}
		seen[consumerUID] = packageDependencyCandidate{
			UID:          consumerUID,
			ID:           pkg.ID,
			ArtifactRef:  pkg.ArtifactRef,
			VersionStart: effectiveSnapshotStart(pkg.SnapshotStart, pkg.VersionStart),
			VersionEnd:   effectiveSnapshotEnd(pkg.SnapshotEnd, pkg.VersionEnd),
		}
	}
	consumers := make([]packageDependencyCandidate, 0, len(seen))
	for _, consumer := range seen {
		consumers = append(consumers, consumer)
	}
	return consumers, nil
}

// reconcilePackageDependencyHistory rewrites consumer rows to the provider row active at each consumer snapshot.
func (s *Storage) reconcilePackageDependencyHistory(ctx context.Context, edges []core.PackageDependencyEdge) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	pairs := packageDependencyPairs(edges)
	if len(pairs) == 0 {
		return nil
	}
	consumerIDs := make([]string, 0, len(pairs))
	providerIDs := make([]string, 0, len(pairs))
	for _, pair := range pairs {
		consumerIDs = append(consumerIDs, pair.ConsumerID)
		providerIDs = append(providerIDs, pair.ProviderID)
	}
	consumerCandidatesByID, err := s.lookupPackageCandidates(ctx, consumerIDs)
	if err != nil {
		return err
	}
	providerCandidatesByID, err := s.lookupPackageCandidates(ctx, providerIDs)
	if err != nil {
		return err
	}
	deleteBuilder := &strings.Builder{}
	setBuilder := &strings.Builder{}
	seenDeletes := make(map[string]struct{})
	seenSets := make(map[string]struct{})
	for _, pair := range pairs {
		consumers := consumerCandidatesByID[pair.ConsumerID]
		providers := providerCandidatesByID[pair.ProviderID]
		for _, consumer := range consumers {
			if strings.TrimSpace(consumer.UID) == "" || consumer.VersionStart <= 0 {
				continue
			}
			resolved, ok := selectPackageDependencyCandidate(providers, packageDependencyRequest{
				ID:       pair.ProviderID,
				Snapshot: consumer.VersionStart,
			})
			targets, err := s.lookupPackageDependencyTargets(ctx, consumer.UID, pair.ProviderID)
			if err != nil {
				return err
			}
			hasResolvedTarget := false
			for _, target := range targets {
				if ok && target.UID == resolved.UID {
					hasResolvedTarget = true
					continue
				}
				key := consumer.UID + "->" + target.UID
				if _, seen := seenDeletes[key]; seen {
					continue
				}
				seenDeletes[key] = struct{}{}
				fmt.Fprintf(deleteBuilder, "<%s> <code.depends_on_package> <%s> .\n", consumer.UID, target.UID)
			}
			if !ok || strings.TrimSpace(resolved.UID) == "" || hasResolvedTarget {
				continue
			}
			key := consumer.UID + "->" + resolved.UID
			if _, seen := seenSets[key]; seen {
				continue
			}
			seenSets[key] = struct{}{}
			fmt.Fprintf(setBuilder, "<%s> <code.depends_on_package> <%s> .\n", consumer.UID, resolved.UID)
		}
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	deleteNQuads := strings.TrimSpace(deleteBuilder.String())
	if deleteNQuads != "" {
		if err := client.DeleteNQuads(ctx, deleteNQuads); err != nil {
			return fmt.Errorf("delete stale package dependency edges: %w", err)
		}
	}
	setNQuads := strings.TrimSpace(setBuilder.String())
	if setNQuads == "" {
		return nil
	}
	if err := client.MutateNQuads(ctx, setNQuads); err != nil {
		return fmt.Errorf("write reconciled package dependency edges: %w", err)
	}
	return nil
}

// providerPackageRequests converts provider package rows into snapshot-aware lookup requests.
func providerPackageRequests(packages []core.Package) []packageDependencyRequest {
	requests := make([]packageDependencyRequest, 0, len(packages))
	seen := make(map[string]struct{}, len(packages))
	for _, pkg := range packages {
		id := strings.TrimSpace(pkg.ID)
		snapshotStart := effectiveSnapshotStart(pkg.Snapshot.Start, pkg.Version.Start)
		if id == "" || snapshotStart <= 0 {
			continue
		}
		key := packageDependencyRequestKey(id, snapshotStart, pkg.ArtifactRef.String())
		if _, ok := seen[key]; ok {
			continue
		}
		seen[key] = struct{}{}
		requests = append(requests, packageDependencyRequest{
			ID:          id,
			Snapshot:    snapshotStart,
			ArtifactRef: pkg.ArtifactRef.String(),
		})
	}
	return requests
}

// lookupPackageUIDsForRequests resolves package node UIDs for snapshot-aware dependency requests.
func (s *Storage) lookupPackageUIDsForRequests(ctx context.Context, requests []packageDependencyRequest) (map[string]string, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	requests = sanitizePackageDependencyRequests(requests)
	if len(requests) == 0 {
		return map[string]string{}, nil
	}
	candidateIDs := make([]string, 0, len(requests))
	for _, request := range requests {
		candidateIDs = append(candidateIDs, request.ID)
	}
	candidatesByID, err := s.lookupPackageCandidates(ctx, candidateIDs)
	if err != nil {
		return nil, err
	}
	results := make(map[string]string, len(requests))
	for _, request := range requests {
		candidates := candidatesByID[request.ID]
		best, ok := selectPackageDependencyCandidate(candidates, request)
		if !ok {
			continue
		}
		results[packageDependencyRequestKey(request.ID, request.Snapshot, request.ArtifactRef)] = best.UID
	}
	return results, nil
}

// lookupPackageCandidates returns package rows keyed by import-path ID.
func (s *Storage) lookupPackageCandidates(ctx context.Context, ids []string) (map[string][]packageDependencyCandidate, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	ids = sanitizeIDs(ids)
	if len(ids) == 0 {
		return map[string][]packageDependencyCandidate{}, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	results := make(map[string][]packageDependencyCandidate, len(ids))
	for _, chunk := range chunkStrings(uniqueStrings(ids), 50) {
		filter := joinFilterClauses("type(code.Package)", fmt.Sprintf("(%s)", buildIDFilter(chunk)))
		query := fmt.Sprintf(`{
			q(func: type(code.Package)) @filter(%s) {
				uid
				id
				artifact_ref
				snapshot_start
				snapshot_end
				version_start
				version_end
			}
		}`, filter)
		raw, err := client.Query(ctx, query)
		if err != nil {
			return nil, fmt.Errorf("query package candidates: %w", err)
		}
		var result struct {
			Q []struct {
				UID           string `json:"uid"`
				ID            string `json:"id"`
				ArtifactRef   string `json:"artifact_ref"`
				SnapshotStart int64  `json:"snapshot_start"`
				SnapshotEnd   int64  `json:"snapshot_end"`
				VersionStart  int64  `json:"version_start"`
				VersionEnd    int64  `json:"version_end"`
			} `json:"q"`
		}
		if err := json.Unmarshal(raw, &result); err != nil {
			return nil, fmt.Errorf("decode package candidates: %w", err)
		}
		for _, node := range result.Q {
			if strings.TrimSpace(node.ID) == "" || strings.TrimSpace(node.UID) == "" {
				continue
			}
			results[node.ID] = append(results[node.ID], packageDependencyCandidate{
				UID:          node.UID,
				ID:           node.ID,
				ArtifactRef:  node.ArtifactRef,
				VersionStart: effectiveSnapshotStart(node.SnapshotStart, node.VersionStart),
				VersionEnd:   effectiveSnapshotEnd(node.SnapshotEnd, node.VersionEnd),
			})
		}
	}
	return results, nil
}

// lookupPackageDependencyTargets returns one consumer row's existing provider targets for a logical import-path ID.
func (s *Storage) lookupPackageDependencyTargets(ctx context.Context, consumerUID string, providerID string) ([]packageDependencyCandidate, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	consumerUID = strings.TrimSpace(consumerUID)
	providerID = strings.TrimSpace(providerID)
	if consumerUID == "" || providerID == "" {
		return nil, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	query := fmt.Sprintf(`{
		q(func: uid(%s)) {
			code.depends_on_package @filter(type(code.Package) AND eq(id, %q)) {
				uid
				id
				artifact_ref
				snapshot_start
				snapshot_end
				version_start
				version_end
			}
		}
	}`, uidSubject(consumerUID), providerID)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return nil, fmt.Errorf("query existing package dependency targets: %w", err)
	}
	var result struct {
		Q []struct {
			Targets []struct {
				UID           string `json:"uid"`
				ID            string `json:"id"`
				ArtifactRef   string `json:"artifact_ref"`
				SnapshotStart int64  `json:"snapshot_start"`
				SnapshotEnd   int64  `json:"snapshot_end"`
				VersionStart  int64  `json:"version_start"`
				VersionEnd    int64  `json:"version_end"`
			} `json:"code.depends_on_package"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("decode existing package dependency targets: %w", err)
	}
	if len(result.Q) == 0 {
		return nil, nil
	}
	targets := make([]packageDependencyCandidate, 0, len(result.Q[0].Targets))
	for _, target := range result.Q[0].Targets {
		if strings.TrimSpace(target.UID) == "" {
			continue
		}
		targets = append(targets, packageDependencyCandidate{
			UID:          target.UID,
			ID:           target.ID,
			ArtifactRef:  target.ArtifactRef,
			VersionStart: effectiveSnapshotStart(target.SnapshotStart, target.VersionStart),
			VersionEnd:   effectiveSnapshotEnd(target.SnapshotEnd, target.VersionEnd),
		})
	}
	return targets, nil
}

// sanitizePackageDependencyRequests trims and deduplicates dependency requests.
func sanitizePackageDependencyRequests(requests []packageDependencyRequest) []packageDependencyRequest {
	clean := make([]packageDependencyRequest, 0, len(requests))
	seen := make(map[string]struct{}, len(requests))
	for _, request := range requests {
		request.ID = strings.TrimSpace(request.ID)
		request.ArtifactRef = strings.TrimSpace(request.ArtifactRef)
		if request.ID == "" || request.Snapshot <= 0 {
			continue
		}
		key := packageDependencyRequestKey(request.ID, request.Snapshot, request.ArtifactRef)
		if _, ok := seen[key]; ok {
			continue
		}
		seen[key] = struct{}{}
		clean = append(clean, request)
	}
	return clean
}

// selectPackageDependencyCandidate chooses the provider package row active for one snapshot request.
func selectPackageDependencyCandidate(candidates []packageDependencyCandidate, request packageDependencyRequest) (packageDependencyCandidate, bool) {
	var (
		best  packageDependencyCandidate
		found bool
	)
	for _, candidate := range candidates {
		if strings.TrimSpace(candidate.UID) == "" {
			continue
		}
		if request.ArtifactRef != "" && strings.TrimSpace(candidate.ArtifactRef) != request.ArtifactRef {
			continue
		}
		if candidate.VersionStart > request.Snapshot {
			continue
		}
		if candidate.VersionEnd < request.Snapshot {
			continue
		}
		if !found || betterPackageDependencyCandidate(candidate, best) {
			best = candidate
			found = true
		}
	}
	return best, found
}

// betterPackageDependencyCandidate reports whether next should replace current.
func betterPackageDependencyCandidate(next, current packageDependencyCandidate) bool {
	if next.VersionStart != current.VersionStart {
		return next.VersionStart > current.VersionStart
	}
	if next.VersionEnd != current.VersionEnd {
		return next.VersionEnd < current.VersionEnd
	}
	if next.ArtifactRef != current.ArtifactRef {
		return next.ArtifactRef < current.ArtifactRef
	}
	return next.UID < current.UID
}

// LookupProjects returns latest project metadata keyed by ID.
func (s *Storage) LookupProjects(ctx context.Context, repoRef core.ArtifactRef, ids []string) (map[string]core.NodeMetadata, error) {
	return s.lookupNodes(ctx, repoRef, ids, "code.Project")
}

// LookupProjectsIntroduced returns earliest introduced metadata for project IDs.
func (s *Storage) LookupProjectsIntroduced(ctx context.Context, repoRef core.ArtifactRef, ids []string) (map[string]core.NodeMetadata, error) {
	return s.lookupIntroduced(ctx, repoRef, ids, "code.Project")
}

// PreviousSnapshot resolves the prior ingested snapshot for the artifact_ref.
func (s *Storage) PreviousSnapshot(ctx context.Context, repoRef core.ArtifactRef, currentStart int64) (int64, error) {
	if s == nil {
		return 0, fmt.Errorf("storage is nil")
	}
	if currentStart <= 0 {
		return 0, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return 0, err
	}
	filter := joinFilterClauses("type(artifact.Metadata)", artifactBranchFilter(repoRef))
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s) {
			current_snapshot
			snapshot_ledger
			ingest_snapshot
			ingest_snapshot_ledger
		}
	}`, artifactRefValue(repoRef), filter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return 0, fmt.Errorf("query repo metadata: %w", err)
	}
	var result struct {
		Q []struct {
			CurrentSnapshot      int64  `json:"current_snapshot"`
			SnapshotLedger       string `json:"snapshot_ledger"`
			IngestSnapshot       int64  `json:"ingest_snapshot"`
			IngestSnapshotLedger string `json:"ingest_snapshot_ledger"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return 0, fmt.Errorf("decode repo metadata: %w", err)
	}
	if len(result.Q) == 0 {
		return s.previousSnapshotFromData(ctx, repoRef, currentStart)
	}
	meta := result.Q[0]
	if strings.TrimSpace(meta.IngestSnapshotLedger) != "" || meta.IngestSnapshot > 0 {
		previous, err := previousSnapshotFromLedger(currentStart, meta.IngestSnapshot, meta.IngestSnapshotLedger)
		if err != nil {
			return 0, err
		}
		return previous, nil
	}
	if strings.TrimSpace(meta.SnapshotLedger) != "" || meta.CurrentSnapshot > 0 {
		previous, err := previousSnapshotFromLedger(currentStart, meta.CurrentSnapshot, meta.SnapshotLedger)
		if err != nil {
			return 0, err
		}
		return previous, nil
	}
	return s.previousSnapshotFromData(ctx, repoRef, currentStart)
}

// LookupPackages returns latest package metadata keyed by ID.
func (s *Storage) LookupPackages(ctx context.Context, repoRef core.ArtifactRef, ids []string) (map[string]core.NodeMetadata, error) {
	return s.lookupNodes(ctx, repoRef, ids, "code.Package")
}

// LookupPackagesIntroduced returns earliest introduced metadata for package IDs.
func (s *Storage) LookupPackagesIntroduced(ctx context.Context, repoRef core.ArtifactRef, ids []string) (map[string]core.NodeMetadata, error) {
	return s.lookupIntroduced(ctx, repoRef, ids, "code.Package")
}

// PackageIDsForFilePaths returns open package IDs containing blocks at the given file paths.
func (s *Storage) PackageIDsForFilePaths(ctx context.Context, repoRef core.ArtifactRef, paths []string) ([]string, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	filter := buildFilePathFilter(paths)
	if filter == "" {
		return nil, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	scopeFilter := joinFilterClauses(
		"type(code.Package)",
		openSnapshotFilter(),
		artifactBranchFilter(repoRef),
	)
	hitsFilter := joinFilterClauses(
		openSnapshotFilter(),
		artifactBranchFilter(repoRef),
		fmt.Sprintf("(%s)", filter),
	)
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s) {
			id
			hits: count(code.contains @filter(%s))
		}
	}`, artifactRefValue(repoRef), scopeFilter, hitsFilter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return nil, fmt.Errorf("query packages for paths: %w", err)
	}
	var result struct {
		Q []struct {
			ID   string `json:"id"`
			Hits int64  `json:"hits"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("decode packages for paths: %w", err)
	}
	return idsWithCount(result.Q), nil
}

// EmptyPackageIDs returns the subset of package IDs with no open blocks remaining.
func (s *Storage) EmptyPackageIDs(ctx context.Context, repoRef core.ArtifactRef, packageIDs []string) ([]string, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	packageIDs = sanitizeIDs(packageIDs)
	if len(packageIDs) == 0 {
		return nil, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	filter := buildIDFilter(packageIDs)
	queryFilter := joinFilterClauses(
		"type(code.Package)",
		openSnapshotFilter(),
		artifactBranchFilter(repoRef),
		fmt.Sprintf("(%s)", filter),
	)
	countFilter := joinFilterClauses(
		openSnapshotFilter(),
		artifactBranchFilter(repoRef),
	)
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s) {
			id
			count: count(code.contains @filter(%s))
		}
	}`, artifactRefValue(repoRef), queryFilter, countFilter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return nil, fmt.Errorf("query empty packages: %w", err)
	}
	var result struct {
		Q []struct {
			ID    string `json:"id"`
			Count int64  `json:"count"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("decode empty packages: %w", err)
	}
	return idsWithZero(result.Q), nil
}

// ProjectIDsForPackageIDs returns project IDs for the provided package IDs.
func (s *Storage) ProjectIDsForPackageIDs(ctx context.Context, repoRef core.ArtifactRef, packageIDs []string) ([]string, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	packageIDs = sanitizeIDs(packageIDs)
	if len(packageIDs) == 0 {
		return nil, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	filter := buildIDFilter(packageIDs)
	queryFilter := joinFilterClauses("type(code.Package)", artifactBranchFilter(repoRef), fmt.Sprintf("(%s)", filter))
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s) {
			parent_id
		}
	}`, artifactRefValue(repoRef), queryFilter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return nil, fmt.Errorf("query package parents: %w", err)
	}
	var result struct {
		Q []struct {
			ParentID string `json:"parent_id"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("decode package parents: %w", err)
	}
	ids := make([]string, 0, len(result.Q))
	for _, row := range result.Q {
		if strings.TrimSpace(row.ParentID) == "" {
			continue
		}
		ids = append(ids, row.ParentID)
	}
	return uniqueStrings(ids), nil
}

// EmptyProjectIDs returns the subset of project IDs with no open packages remaining.
func (s *Storage) EmptyProjectIDs(ctx context.Context, repoRef core.ArtifactRef, projectIDs []string) ([]string, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	projectIDs = sanitizeIDs(projectIDs)
	if len(projectIDs) == 0 {
		return nil, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	filter := buildIDFilter(projectIDs)
	queryFilter := joinFilterClauses(
		"type(code.Project)",
		openSnapshotFilter(),
		artifactBranchFilter(repoRef),
		fmt.Sprintf("(%s)", filter),
	)
	countFilter := joinFilterClauses(
		openSnapshotFilter(),
		artifactBranchFilter(repoRef),
	)
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s) {
			id
			count: count(code.contains @filter(%s))
		}
	}`, artifactRefValue(repoRef), queryFilter, countFilter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return nil, fmt.Errorf("query empty projects: %w", err)
	}
	var result struct {
		Q []struct {
			ID    string `json:"id"`
			Count int64  `json:"count"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("decode empty projects: %w", err)
	}
	return idsWithZero(result.Q), nil
}

// LookupBlocks returns latest block metadata keyed by ID.
func (s *Storage) LookupBlocks(ctx context.Context, repoRef core.ArtifactRef, ids []string) (map[string]core.NodeMetadata, error) {
	return s.lookupNodes(ctx, repoRef, ids, "code.Block")
}

// LookupBlocksIntroduced returns earliest introduced metadata for block IDs.
func (s *Storage) LookupBlocksIntroduced(ctx context.Context, repoRef core.ArtifactRef, ids []string) (map[string]core.NodeMetadata, error) {
	return s.lookupIntroduced(ctx, repoRef, ids, "code.Block")
}

// CloseProjects closes open project nodes by ID with semver and snapshot end bounds before currentStart.
func (s *Storage) CloseProjects(ctx context.Context, repoRef core.ArtifactRef, ids []string, versionEnd int64, snapshotEnd int64, commitTimestampEnd int64, currentStart int64) error {
	return s.closeNodes(ctx, repoRef, ids, "code.Project", optionalInt64(versionEnd), optionalInt64(snapshotEnd), nil, nil, nil, optionalInt64(commitTimestampEnd), currentStart)
}

// CloseProjectsDefinition closes project definitions by ID with semver and snapshot end bounds before currentStart.
func (s *Storage) CloseProjectsDefinition(ctx context.Context, repoRef core.ArtifactRef, ids []string, definitionVersionEnd int64, definitionSnapshotEnd int64, definitionCommitEnd string, commitTimestampEnd int64, currentStart int64) error {
	return s.closeNodes(ctx, repoRef, ids, "code.Project", nil, nil, optionalInt64(definitionVersionEnd), optionalInt64(definitionSnapshotEnd), &definitionCommitEnd, optionalInt64(commitTimestampEnd), currentStart)
}

// ClosePackages closes open package nodes by ID with semver and snapshot end bounds before currentStart.
func (s *Storage) ClosePackages(ctx context.Context, repoRef core.ArtifactRef, ids []string, versionEnd int64, snapshotEnd int64, commitTimestampEnd int64, currentStart int64) error {
	return s.closeNodes(ctx, repoRef, ids, "code.Package", optionalInt64(versionEnd), optionalInt64(snapshotEnd), nil, nil, nil, optionalInt64(commitTimestampEnd), currentStart)
}

// ClosePackagesDefinition closes package definitions by ID with semver and snapshot end bounds before currentStart.
func (s *Storage) ClosePackagesDefinition(ctx context.Context, repoRef core.ArtifactRef, ids []string, definitionVersionEnd int64, definitionSnapshotEnd int64, definitionCommitEnd string, commitTimestampEnd int64, currentStart int64) error {
	return s.closeNodes(ctx, repoRef, ids, "code.Package", nil, nil, optionalInt64(definitionVersionEnd), optionalInt64(definitionSnapshotEnd), &definitionCommitEnd, optionalInt64(commitTimestampEnd), currentStart)
}

// CloseBlocks closes open block nodes by ID with semver and snapshot end bounds before currentStart.
func (s *Storage) CloseBlocks(ctx context.Context, repoRef core.ArtifactRef, ids []string, versionEnd int64, snapshotEnd int64, commitTimestampEnd int64, currentStart int64) error {
	return s.closeNodes(ctx, repoRef, ids, "code.Block", optionalInt64(versionEnd), optionalInt64(snapshotEnd), nil, nil, nil, optionalInt64(commitTimestampEnd), currentStart)
}

// CloseBlocksDefinition closes block definitions by ID with semver and snapshot end bounds before currentStart.
func (s *Storage) CloseBlocksDefinition(ctx context.Context, repoRef core.ArtifactRef, ids []string, definitionVersionEnd int64, definitionSnapshotEnd int64, definitionCommitEnd string, commitTimestampEnd int64, currentStart int64) error {
	return s.closeNodes(ctx, repoRef, ids, "code.Block", nil, nil, optionalInt64(definitionVersionEnd), optionalInt64(definitionSnapshotEnd), &definitionCommitEnd, optionalInt64(commitTimestampEnd), currentStart)
}

// DeleteRun deletes staged nodes and edges for a run_id under a artifact_ref.
func (s *Storage) DeleteRun(ctx context.Context, repoRef core.ArtifactRef, runID string) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	if strings.TrimSpace(runID) == "" {
		return fmt.Errorf("run id is empty")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	filter := joinFilterClauses(fmt.Sprintf("eq(run_id, %q)", runID), artifactBranchFilter(repoRef))
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s) { uid }
	}`, artifactRefValue(repoRef), filter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return fmt.Errorf("query run nodes: %w", err)
	}
	var result struct {
		Q []struct {
			UID string `json:"uid"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return fmt.Errorf("decode run query: %w", err)
	}
	if len(result.Q) == 0 {
		return nil
	}
	builder := &strings.Builder{}
	for _, node := range result.Q {
		fmt.Fprintf(builder, "<%s> * * .\n", node.UID)
	}
	if err := client.DeleteNQuads(ctx, builder.String()); err != nil {
		return fmt.Errorf("delete run data: %w", err)
	}
	return nil
}

// CloseFilePaths closes open blocks for the artifact_ref matching the file paths with semver and snapshot end bounds.
func (s *Storage) CloseFilePaths(ctx context.Context, repoRef core.ArtifactRef, paths []string, versionEnd int64, snapshotEnd int64, commitTimestampEnd int64) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	if len(paths) == 0 {
		return nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	filters := make([]string, 0, len(paths))
	for _, path := range paths {
		path = strings.TrimSpace(path)
		if path == "" {
			continue
		}
		filters = append(filters, fmt.Sprintf("eq(file_path, %q)", path))
	}
	if len(filters) == 0 {
		return nil
	}
	queryFilter := joinFilterClauses(
		"type(code.Block)",
		openSnapshotFilter(),
		artifactBranchFilter(repoRef),
		fmt.Sprintf("(%s)", strings.Join(filters, " OR ")),
	)
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s) { uid }
	}`, artifactRefValue(repoRef), queryFilter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return fmt.Errorf("query file paths: %w", err)
	}
	var result struct {
		Q []struct {
			UID string `json:"uid"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return fmt.Errorf("decode file path query: %w", err)
	}
	if len(result.Q) == 0 {
		return nil
	}
	builder := &strings.Builder{}
	for _, node := range result.Q {
		subject := uidSubject(node.UID)
		if versionEnd > 0 {
			writeInt(builder, subject, "version_end", versionEnd)
		}
		if snapshotEnd > 0 {
			writeInt(builder, subject, "snapshot_end", snapshotEnd)
		}
		if commitTimestampEnd > 0 {
			writeInt(builder, subject, "commit_timestamp_end", commitTimestampEnd)
		}
	}
	if err := client.MutateNQuads(ctx, builder.String()); err != nil {
		return fmt.Errorf("close file path data: %w", err)
	}
	return nil
}

// CloseFilePathsDefinition closes definition metadata for blocks at the given file paths with semver and snapshot end bounds.
func (s *Storage) CloseFilePathsDefinition(ctx context.Context, repoRef core.ArtifactRef, paths []string, definitionVersionEnd int64, definitionSnapshotEnd int64, definitionCommitEnd string, commitTimestampEnd int64) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	if len(paths) == 0 {
		return nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	filters := make([]string, 0, len(paths))
	for _, path := range paths {
		path = strings.TrimSpace(path)
		if path == "" {
			continue
		}
		filters = append(filters, fmt.Sprintf("eq(file_path, %q)", path))
	}
	if len(filters) == 0 {
		return nil
	}
	queryFilter := joinFilterClauses(
		"type(code.Block)",
		openSnapshotFilter(),
		artifactBranchFilter(repoRef),
		fmt.Sprintf("(%s)", strings.Join(filters, " OR ")),
	)
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s) { uid }
	}`, artifactRefValue(repoRef), queryFilter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return fmt.Errorf("query definition file paths: %w", err)
	}
	var result struct {
		Q []struct {
			UID string `json:"uid"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return fmt.Errorf("decode definition file path query: %w", err)
	}
	if len(result.Q) == 0 {
		return nil
	}
	builder := &strings.Builder{}
	for _, node := range result.Q {
		subject := uidSubject(node.UID)
		if definitionVersionEnd > 0 {
			writeInt(builder, subject, "definition_version_end", definitionVersionEnd)
		}
		if definitionSnapshotEnd > 0 {
			writeInt(builder, subject, "definition_snapshot_end", definitionSnapshotEnd)
		}
		writeString(builder, subject, "definition_commit_end", definitionCommitEnd)
		if commitTimestampEnd > 0 {
			writeInt(builder, subject, "commit_timestamp_end", commitTimestampEnd)
		}
	}
	if err := client.MutateNQuads(ctx, builder.String()); err != nil {
		return fmt.Errorf("close definition file path data: %w", err)
	}
	return nil
}

// lookupNodes fetches latest node metadata keyed by ID.
func (s *Storage) lookupNodes(ctx context.Context, repoRef core.ArtifactRef, ids []string, typeName string) (map[string]core.NodeMetadata, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	ids = sanitizeIDs(ids)
	if len(ids) == 0 {
		return map[string]core.NodeMetadata{}, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	results := make(map[string]core.NodeMetadata)
	versionStarts := make(map[string]int64)
	for _, chunk := range chunkStrings(ids, 50) {
		filter := buildIDFilter(chunk)
		queryFilter := joinFilterClauses("type("+typeName+")", artifactBranchFilter(repoRef), fmt.Sprintf("(%s)", filter))
		query := fmt.Sprintf(`{
			q(func: eq(artifact_ref, %q)) @filter(%s) {
				id
				snapshot_start
				snapshot_end
				version_start
				version_end
				version_semver_str
				version_timestamp
				introduced_version
				introduced_commit
				definition_version_start
				definition_version_end
				definition_snapshot_start
				definition_snapshot_end
				definition_commit_start
				definition_commit_end
				commit_timestamp_end
				latest_commit
				commit_membership
			}
		}`, artifactRefValue(repoRef), queryFilter)
		raw, err := client.Query(ctx, query)
		if err != nil {
			return nil, fmt.Errorf("query %s nodes: %w", typeName, err)
		}
		var result struct {
			Q []struct {
				ID                      string   `json:"id"`
				SnapshotStart           int64    `json:"snapshot_start"`
				SnapshotEnd             int64    `json:"snapshot_end"`
				VersionStart            int64    `json:"version_start"`
				VersionEnd              int64    `json:"version_end"`
				VersionSemverStr        string   `json:"version_semver_str"`
				VersionTimestamp        int64    `json:"version_timestamp"`
				IntroducedVersion       int64    `json:"introduced_version"`
				IntroducedCommit        string   `json:"introduced_commit"`
				DefinitionVersionStart  int64    `json:"definition_version_start"`
				DefinitionVersionEnd    int64    `json:"definition_version_end"`
				DefinitionSnapshotStart int64    `json:"definition_snapshot_start"`
				DefinitionSnapshotEnd   int64    `json:"definition_snapshot_end"`
				DefinitionCommitStart   string   `json:"definition_commit_start"`
				DefinitionCommitEnd     string   `json:"definition_commit_end"`
				CommitTimestampEnd      int64    `json:"commit_timestamp_end"`
				LatestCommit            string   `json:"latest_commit"`
				CommitMembership        []string `json:"commit_membership"`
			} `json:"q"`
		}
		if err := json.Unmarshal(raw, &result); err != nil {
			return nil, fmt.Errorf("decode %s nodes: %w", typeName, err)
		}
		for _, node := range result.Q {
			if node.ID == "" {
				continue
			}
			start := effectiveSnapshotStart(node.SnapshotStart, node.VersionStart)
			end := effectiveSnapshotEnd(node.SnapshotEnd, node.VersionEnd)
			currentStart, ok := versionStarts[node.ID]
			if ok && start <= currentStart {
				continue
			}
			versionStarts[node.ID] = start
			results[node.ID] = core.NodeMetadata{
				ID:                      node.ID,
				SnapshotStart:           start,
				SnapshotEnd:             end,
				IntroducedVersion:       node.IntroducedVersion,
				IntroducedCommit:        node.IntroducedCommit,
				DefinitionVersionStart:  node.DefinitionVersionStart,
				DefinitionVersionEnd:    node.DefinitionVersionEnd,
				DefinitionSnapshotStart: node.DefinitionSnapshotStart,
				DefinitionSnapshotEnd:   node.DefinitionSnapshotEnd,
				DefinitionCommitStart:   node.DefinitionCommitStart,
				DefinitionCommitEnd:     node.DefinitionCommitEnd,
				VersionSemverStr:        node.VersionSemverStr,
				VersionTimestamp:        node.VersionTimestamp,
				CommitTimestampEnd:      node.CommitTimestampEnd,
				LatestCommit:            node.LatestCommit,
				CommitMembership:        node.CommitMembership,
			}
		}
	}
	return results, nil
}

// lookupIntroduced fetches the earliest introduced metadata for IDs across all history.
func (s *Storage) lookupIntroduced(ctx context.Context, repoRef core.ArtifactRef, ids []string, typeName string) (map[string]core.NodeMetadata, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	ids = sanitizeIDs(ids)
	if len(ids) == 0 {
		return map[string]core.NodeMetadata{}, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	results := make(map[string]core.NodeMetadata)
	for _, chunk := range chunkStrings(ids, 50) {
		filter := buildIDFilter(chunk)
		queryFilter := joinFilterClauses("type("+typeName+")", artifactBranchFilter(repoRef), fmt.Sprintf("(%s)", filter))
		query := fmt.Sprintf(`{
			q(func: eq(artifact_ref, %q)) @filter(%s) {
				id
				introduced_version
				introduced_commit
				commit_membership
			}
		}`, artifactRefValue(repoRef), queryFilter)
		raw, err := client.Query(ctx, query)
		if err != nil {
			return nil, fmt.Errorf("query %s introduced nodes: %w", typeName, err)
		}
		var result struct {
			Q []struct {
				ID                string   `json:"id"`
				IntroducedVersion int64    `json:"introduced_version"`
				IntroducedCommit  string   `json:"introduced_commit"`
				CommitMembership  []string `json:"commit_membership"`
			} `json:"q"`
		}
		if err := json.Unmarshal(raw, &result); err != nil {
			return nil, fmt.Errorf("decode %s introduced nodes: %w", typeName, err)
		}
		for _, node := range result.Q {
			if node.ID == "" {
				continue
			}
			current, ok := results[node.ID]
			if !ok {
				results[node.ID] = core.NodeMetadata{
					ID:                node.ID,
					IntroducedVersion: node.IntroducedVersion,
					IntroducedCommit:  node.IntroducedCommit,
					CommitMembership:  node.CommitMembership,
				}
				continue
			}
			if node.IntroducedVersion > 0 && (current.IntroducedVersion == 0 || node.IntroducedVersion < current.IntroducedVersion) {
				current.IntroducedVersion = node.IntroducedVersion
				current.IntroducedCommit = node.IntroducedCommit
				results[node.ID] = current
				continue
			}
			if node.IntroducedVersion == current.IntroducedVersion && current.IntroducedCommit == "" && node.IntroducedCommit != "" {
				current.IntroducedCommit = node.IntroducedCommit
				results[node.ID] = current
			}
		}
	}
	return results, nil
}

// snapshotEntry captures a single entry in the snapshot ledger.
type snapshotEntry struct {
	SnapshotInt int64  `json:"snapshot_int"`
	VersionInt  int64  `json:"version_int"`
	Commit      string `json:"commit"`
	Timestamp   int64  `json:"timestamp"`
}

// previousSnapshotFromLedger returns the latest snapshot before currentStart.
func previousSnapshotFromLedger(currentStart int64, currentSnapshot int64, rawLedger string) (int64, error) {
	previous := int64(0)
	if strings.TrimSpace(rawLedger) != "" {
		var ledger []snapshotEntry
		if err := json.Unmarshal([]byte(rawLedger), &ledger); err != nil {
			return 0, fmt.Errorf("parse snapshot ledger: %w", err)
		}
		for _, entry := range ledger {
			snapshot := entry.SnapshotInt
			if snapshot <= 0 {
				snapshot = entry.VersionInt
			}
			if snapshot > 0 && snapshot < currentStart && snapshot > previous {
				previous = snapshot
			}
		}
	}
	if previous == 0 && currentSnapshot > 0 && currentSnapshot < currentStart {
		previous = currentSnapshot
	}
	return previous, nil
}

// previousSnapshotFromData queries for the latest snapshot_start before currentStart.
func (s *Storage) previousSnapshotFromData(ctx context.Context, repoRef core.ArtifactRef, currentStart int64) (int64, error) {
	if s == nil {
		return 0, fmt.Errorf("storage is nil")
	}
	if currentStart <= 0 {
		return 0, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return 0, err
	}
	queryFilter := joinFilterClauses("type(code.Block)", beforeSnapshotFilter(currentStart), artifactBranchFilter(repoRef))
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s) {
			snapshot_start
			version_start
		}
	}`, artifactRefValue(repoRef), queryFilter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return 0, fmt.Errorf("query prior snapshots: %w", err)
	}
	var result struct {
		Q []struct {
			SnapshotStart int64 `json:"snapshot_start"`
			VersionStart  int64 `json:"version_start"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return 0, fmt.Errorf("decode prior snapshots: %w", err)
	}
	previous := int64(0)
	for _, row := range result.Q {
		start := effectiveSnapshotStart(row.SnapshotStart, row.VersionStart)
		if start > previous && start < currentStart {
			previous = start
		}
	}
	return previous, nil
}

// closeNodes closes open nodes by ID with optional version and definition metadata updates before currentStart.
func (s *Storage) closeNodes(ctx context.Context, repoRef core.ArtifactRef, ids []string, typeName string, versionEnd *int64, snapshotEnd *int64, definitionVersionEnd *int64, definitionSnapshotEnd *int64, definitionCommitEnd *string, commitTimestampEnd *int64, currentStart int64) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	ids = sanitizeIDs(ids)
	if len(ids) == 0 {
		return nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	for _, chunk := range chunkStrings(ids, 50) {
		filter := buildIDFilter(chunk)
		queryFilter := joinFilterClauses(
			"type("+typeName+")",
			openSnapshotFilter(),
			beforeSnapshotFilter(currentStart),
			artifactBranchFilter(repoRef),
			fmt.Sprintf("(%s)", filter),
		)
		query := fmt.Sprintf(`{
			q(func: eq(artifact_ref, %q)) @filter(%s) { uid }
		}`, artifactRefValue(repoRef), queryFilter)
		raw, err := client.Query(ctx, query)
		if err != nil {
			return fmt.Errorf("query %s uids: %w", typeName, err)
		}
		var result struct {
			Q []struct {
				UID string `json:"uid"`
			} `json:"q"`
		}
		if err := json.Unmarshal(raw, &result); err != nil {
			return fmt.Errorf("decode %s uids: %w", typeName, err)
		}
		if len(result.Q) == 0 {
			continue
		}
		builder := &strings.Builder{}
		for _, node := range result.Q {
			subject := uidSubject(node.UID)
			if versionEnd != nil {
				writeInt(builder, subject, "version_end", *versionEnd)
			}
			if snapshotEnd != nil {
				writeInt(builder, subject, "snapshot_end", *snapshotEnd)
			}
			if definitionVersionEnd != nil {
				writeInt(builder, subject, "definition_version_end", *definitionVersionEnd)
			}
			if definitionSnapshotEnd != nil {
				writeInt(builder, subject, "definition_snapshot_end", *definitionSnapshotEnd)
			}
			if definitionCommitEnd != nil {
				writeString(builder, subject, "definition_commit_end", *definitionCommitEnd)
			}
			if commitTimestampEnd != nil {
				writeInt(builder, subject, "commit_timestamp_end", *commitTimestampEnd)
			}
		}
		if err := client.MutateNQuads(ctx, builder.String()); err != nil {
			return fmt.Errorf("close %s nodes: %w", typeName, err)
		}
	}
	return nil
}

// optionalInt64 returns a pointer for positive values and nil otherwise.
func optionalInt64(value int64) *int64 {
	if value <= 0 {
		return nil
	}
	return &value
}

// getClient lazily opens the Dgraph client for the adapter.
func (s *Storage) getClient(ctx context.Context) (*Client, error) {
	if s.client != nil {
		return s.client, nil
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.client != nil {
		return s.client, nil
	}
	client, err := Open(s.addr)
	if err != nil {
		return nil, fmt.Errorf("open dgraph client: %w", err)
	}
	s.client = client
	return client, nil
}

// getSchemaSetter returns the configured schema setter or the lazily opened client.
func (s *Storage) getSchemaSetter(ctx context.Context) (SchemaSetter, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	if s.schemaSetter != nil {
		return s.schemaSetter, nil
	}
	return s.getClient(ctx)
}

// Close releases the lazily initialized Dgraph client.
func (s *Storage) Close() error {
	if s == nil {
		return nil
	}
	s.mu.Lock()
	client := s.client
	s.client = nil
	s.mu.Unlock()
	if client == nil {
		return nil
	}
	return client.Close()
}

// writeType emits a dgraph.type triple for a subject.
func writeType(b *strings.Builder, subject, dgraphType string) {
	if subject == "" || dgraphType == "" {
		return
	}
	fmt.Fprintf(b, "%s <dgraph.type> %s .\n", subject, strconv.Quote(dgraphType))
}

// writeArtifactIdentity writes artifact lineage predicates for a subject.
func writeArtifactIdentity(b *strings.Builder, subject string, ref core.ArtifactRef) {
	writeString(b, subject, "artifact_id", ref.ArtifactID)
	writeString(b, subject, "branch", ref.Branch)
	writeString(b, subject, "artifact_ref", artifactRefValue(ref))
}

// artifactRefValue returns the canonical artifact_ref value stored in Dgraph.
func artifactRefValue(ref core.ArtifactRef) string {
	return strings.TrimSpace(ref.String())
}

// sourceRefValue returns the canonical source_ref value stored in Dgraph.
func sourceRefValue(sourceID string, branch string) string {
	sourceID = strings.TrimSpace(sourceID)
	branch = strings.TrimSpace(branch)
	if sourceID == "" {
		return ""
	}
	if branch == "" {
		return sourceID
	}
	return fmt.Sprintf("%s@%s", sourceID, branch)
}

// artifactBranchFilter returns a branch filter clause when a branch is provided.
func artifactBranchFilter(ref core.ArtifactRef) string {
	branch := strings.TrimSpace(ref.Branch)
	if branch == "" {
		return ""
	}
	return fmt.Sprintf("eq(branch, %q)", branch)
}

// joinFilterClauses joins non-empty filter clauses with AND.
func joinFilterClauses(clauses ...string) string {
	clean := make([]string, 0, len(clauses))
	for _, clause := range clauses {
		clause = strings.TrimSpace(clause)
		if clause == "" {
			continue
		}
		clean = append(clean, clause)
	}
	return strings.Join(clean, " AND ")
}

// writeString emits a string predicate triple.
func writeString(b *strings.Builder, subject, predicate, value string) {
	if subject == "" || predicate == "" || value == "" {
		return
	}
	fmt.Fprintf(b, "%s <%s> %s .\n", subject, predicate, strconv.Quote(value))
}

// writeStrings emits a repeated string predicate.
func writeStrings(b *strings.Builder, subject, predicate string, values []string) {
	for _, value := range values {
		writeString(b, subject, predicate, value)
	}
}

// writeJSON marshals value as JSON and writes it as a string predicate.
func writeJSON(b *strings.Builder, subject, predicate string, value any) error {
	if subject == "" || predicate == "" || value == nil {
		return nil
	}
	switch typed := value.(type) {
	case map[string]string:
		if len(typed) == 0 {
			return nil
		}
	case map[string][]core.DependencyRelation:
		if len(typed) == 0 {
			return nil
		}
	}
	raw, err := json.Marshal(value)
	if err != nil {
		return fmt.Errorf("marshal %s: %w", predicate, err)
	}
	writeString(b, subject, predicate, string(raw))
	return nil
}

// writeInt emits an int predicate triple.
func writeInt(b *strings.Builder, subject, predicate string, value int64) {
	if subject == "" || predicate == "" {
		return
	}
	fmt.Fprintf(b, "%s <%s> %s .\n", subject, predicate, strconv.Quote(strconv.FormatInt(value, 10)))
}

// writeBool emits a boolean predicate triple.
func writeBool(b *strings.Builder, subject, predicate string, value bool) {
	if subject == "" || predicate == "" {
		return
	}
	fmt.Fprintf(b, "%s <%s> %s .\n", subject, predicate, strconv.Quote(strconv.FormatBool(value)))
}

// formatFacets builds the Dgraph facet list for a block dependency edge.
func formatFacets(async, deferred bool, line, col int) string {
	var parts []string
	if async {
		parts = append(parts, "async=true")
	}
	if deferred {
		parts = append(parts, "deferred=true")
	}
	if line > 0 {
		parts = append(parts, fmt.Sprintf("line=%d", line))
	}
	if col > 0 {
		parts = append(parts, fmt.Sprintf("col=%d", col))
	}
	if len(parts) == 0 {
		return ""
	}
	return " (" + strings.Join(parts, ", ") + ")"
}

// formatPackageFacets builds the Dgraph facet list for package dependencies.
func formatPackageFacets(moduleVersion string) string {
	if moduleVersion == "" {
		return ""
	}
	return " (module_version=" + strconv.Quote(moduleVersion) + ")"
}

// sanitizeIDs trims and filters empty IDs.
func sanitizeIDs(ids []string) []string {
	clean := make([]string, 0, len(ids))
	for _, id := range ids {
		id = strings.TrimSpace(id)
		if id == "" {
			continue
		}
		clean = append(clean, id)
	}
	return clean
}

// uniqueStrings returns unique values in insertion order.
func uniqueStrings(values []string) []string {
	seen := make(map[string]struct{}, len(values))
	unique := make([]string, 0, len(values))
	for _, value := range values {
		value = strings.TrimSpace(value)
		if value == "" {
			continue
		}
		if _, ok := seen[value]; ok {
			continue
		}
		seen[value] = struct{}{}
		unique = append(unique, value)
	}
	return unique
}

// uniqueSortedStrings returns trimmed unique values in stable sorted order.
func uniqueSortedStrings(values []string) []string {
	unique := uniqueStrings(values)
	sort.Strings(unique)
	if len(unique) == 0 {
		return nil
	}
	return unique
}

// mergedStringSlices returns a stable unique union of both string slices.
func mergedStringSlices(left []string, right []string) []string {
	merged := make([]string, 0, len(left)+len(right))
	merged = append(merged, left...)
	merged = append(merged, right...)
	return uniqueSortedStrings(merged)
}

// mergedStringMaps returns a merged string map with explicit left-hand values taking precedence.
func mergedStringMaps(left map[string]string, right map[string]string) map[string]string {
	if len(left) == 0 && len(right) == 0 {
		return nil
	}
	merged := make(map[string]string, len(left)+len(right))
	for key, value := range right {
		key = strings.TrimSpace(key)
		if key == "" {
			continue
		}
		merged[key] = strings.TrimSpace(value)
	}
	for key, value := range left {
		key = strings.TrimSpace(key)
		if key == "" {
			continue
		}
		merged[key] = strings.TrimSpace(value)
	}
	if len(merged) == 0 {
		return nil
	}
	return merged
}

// cloneStringMap returns a trimmed shallow copy of one string map.
func cloneStringMap(values map[string]string) map[string]string {
	if len(values) == 0 {
		return nil
	}
	cloned := make(map[string]string, len(values))
	for key, value := range values {
		key = strings.TrimSpace(key)
		if key == "" {
			continue
		}
		cloned[key] = strings.TrimSpace(value)
	}
	if len(cloned) == 0 {
		return nil
	}
	return cloned
}

// sortedStringMapKeys returns sorted trimmed keys from a string map.
func sortedStringMapKeys(values map[string]string) []string {
	if len(values) == 0 {
		return nil
	}
	keys := make([]string, 0, len(values))
	for key := range values {
		key = strings.TrimSpace(key)
		if key == "" {
			continue
		}
		keys = append(keys, key)
	}
	if len(keys) == 0 {
		return nil
	}
	sort.Strings(keys)
	return keys
}

// firstNonEmpty returns the first non-empty trimmed string.
func firstNonEmpty(values ...string) string {
	for _, value := range values {
		value = strings.TrimSpace(value)
		if value != "" {
			return value
		}
	}
	return ""
}

// setKeys returns the unique keys from a string set in a stable order.
func setKeys(values map[string]struct{}) []string {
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

// buildFilePathFilter builds an OR filter for file_path predicates.
func buildFilePathFilter(paths []string) string {
	parts := make([]string, 0, len(paths))
	for _, path := range paths {
		path = strings.TrimSpace(path)
		if path == "" {
			continue
		}
		parts = append(parts, fmt.Sprintf("eq(file_path, %q)", path))
	}
	return strings.Join(parts, " OR ")
}

// idsWithCount extracts IDs from result rows that have a positive hit count.
func idsWithCount(rows []struct {
	ID   string `json:"id"`
	Hits int64  `json:"hits"`
},
) []string {
	ids := make([]string, 0, len(rows))
	for _, row := range rows {
		if row.Hits <= 0 || strings.TrimSpace(row.ID) == "" {
			continue
		}
		ids = append(ids, row.ID)
	}
	return uniqueStrings(ids)
}

// idsWithZero extracts IDs from result rows that have a zero count.
func idsWithZero(rows []struct {
	ID    string `json:"id"`
	Count int64  `json:"count"`
},
) []string {
	ids := make([]string, 0, len(rows))
	for _, row := range rows {
		if row.Count != 0 || strings.TrimSpace(row.ID) == "" {
			continue
		}
		ids = append(ids, row.ID)
	}
	return uniqueStrings(ids)
}

// chunkStrings splits a slice into fixed-size chunks.
func chunkStrings(values []string, size int) [][]string {
	if size <= 0 || len(values) == 0 {
		return nil
	}
	var chunks [][]string
	for start := 0; start < len(values); start += size {
		end := start + size
		if end > len(values) {
			end = len(values)
		}
		chunks = append(chunks, values[start:end])
	}
	return chunks
}

// buildIDFilter builds an OR filter for the provided IDs.
func buildIDFilter(ids []string) string {
	parts := make([]string, 0, len(ids))
	for _, id := range ids {
		parts = append(parts, fmt.Sprintf("eq(id, %q)", id))
	}
	return strings.Join(parts, " OR ")
}

// uidSubject wraps a uid string for NQuad subjects.
func uidSubject(uid string) string {
	uid = strings.TrimSpace(uid)
	if uid == "" {
		return ""
	}
	if strings.HasPrefix(uid, "<") {
		return uid
	}
	return "<" + uid + ">"
}
