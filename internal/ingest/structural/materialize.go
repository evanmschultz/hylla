// Package structural orchestrates structural ingest for code.
package structural

import (
	"context"
	"reflect"
	"sort"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// materializationResult splits the analyzed current world from the rows that must be rewritten or left open for metadata-only updates.
type materializationResult struct {
	Observed          core.StructuralBatch
	Persisted         core.StructuralBatch
	MetadataOnly      core.StructuralBatch
	DefinitionChanged structuralChangeSet
}

// BatchCounts summarizes node counts for one structural batch scope.
type BatchCounts struct {
	Blocks   int // Blocks is the number of block rows in the scope.
	Packages int // Packages is the number of package rows in the scope.
	Projects int // Projects is the number of project rows in the scope.
}

// Total returns the total number of rows represented by the counts.
func (c BatchCounts) Total() int {
	return c.Blocks + c.Packages + c.Projects
}

// MaterializationSummary describes how one structural pass split observed rows.
type MaterializationSummary struct {
	Observed          BatchCounts // Observed counts every row seen in the widened structural world.
	MetadataTouched   BatchCounts // MetadataTouched counts live rows whose commit metadata was touched for the current commit.
	Persisted         BatchCounts // Persisted counts rows that received new current-snapshot UIDs.
	MetadataOnly      BatchCounts // MetadataOnly counts rows that stayed on their existing live UID after metadata touch.
	DefinitionChanged BatchCounts // DefinitionChanged counts rows whose own normalized definition changed.
}

// structuralChangeSet records nodes whose own definition/content changed in this snapshot.
type structuralChangeSet struct {
	BlockIDs   map[string]struct{}
	PackageIDs map[string]struct{}
	ProjectIDs map[string]struct{}
}

// structuralBatchIndex accelerates structural comparisons and reverse-impact walks.
type structuralBatchIndex struct {
	Blocks                     map[string]core.Block
	Packages                   map[string]core.Package
	Projects                   map[string]core.Project
	ParentsByChild             map[string][]string
	ReverseDependsByTarget     map[string][]string
	ReverseDefinesByTarget     map[string][]string
	ReversePackageDepsByTarget map[string][]string
}

// materializeBatch narrows the widened analysis batch down to rows that need new UIDs.
func (s *Service) materializeBatch(ctx context.Context, req Request, observed core.StructuralBatch) (materializationResult, error) {
	result := materializationResult{
		Observed:          observed,
		Persisted:         core.StructuralBatch{},
		MetadataOnly:      core.StructuralBatch{},
		DefinitionChanged: newStructuralChangeSet(),
	}
	if len(observed.Blocks)+len(observed.Packages)+len(observed.Projects) == 0 {
		return result, nil
	}

	prior, err := s.storage.LoadOpenStructuralBatch(ctx, req.ArtifactRef, idsForBlocks(observed.Blocks), idsForPackages(observed.Packages), idsForProjects(observed.Projects))
	if err != nil {
		return materializationResult{}, err
	}
	return materializeComparedBatch(observed, prior), nil
}

// materializeComparedBatch computes impacted rows from the observed current world and the prior open rows.
func materializeComparedBatch(observed core.StructuralBatch, prior core.StructuralBatch) materializationResult {
	result := materializationResult{
		Observed:          observed,
		Persisted:         core.StructuralBatch{},
		DefinitionChanged: newStructuralChangeSet(),
	}
	if len(prior.Blocks)+len(prior.Packages)+len(prior.Projects) == 0 {
		result.Persisted = observed
		result.MetadataOnly = core.StructuralBatch{}
		result.DefinitionChanged = allDefinitionChanged(observed)
		return result
	}

	currentIndex := newStructuralBatchIndex(observed)
	priorIndex := newStructuralBatchIndex(prior)
	impactedBlocks := make(map[string]struct{})
	impactedPackages := make(map[string]struct{})
	impactedProjects := make(map[string]struct{})

	for _, block := range observed.Blocks {
		priorBlock, ok := priorIndex.Blocks[block.ID]
		if !ok || !blockDefinitionEqual(block, priorBlock, currentIndex, priorIndex) {
			result.DefinitionChanged.addBlock(block.ID)
			impactedBlocks[block.ID] = struct{}{}
		}
	}
	for _, pkg := range observed.Packages {
		priorPackage, ok := priorIndex.Packages[pkg.ID]
		if !ok || !packageDefinitionEqual(pkg, priorPackage, currentIndex, priorIndex) {
			result.DefinitionChanged.addPackage(pkg.ID)
			impactedPackages[pkg.ID] = struct{}{}
		}
	}
	for _, project := range observed.Projects {
		priorProject, ok := priorIndex.Projects[project.ID]
		if !ok || !projectDefinitionEqual(project, priorProject) {
			result.DefinitionChanged.addProject(project.ID)
			impactedProjects[project.ID] = struct{}{}
		}
	}

	propagateBoundedStructuralImpact(currentIndex, result.DefinitionChanged, impactedBlocks, impactedPackages, impactedProjects)
	result.Persisted = filterStructuralBatch(observed, impactedBlocks, impactedPackages, impactedProjects)
	result.MetadataOnly = metadataOnlyStructuralBatch(observed, result.Persisted)
	return result
}

// summarizeMaterialization converts one materialization result into operator-facing counts.
func summarizeMaterialization(result materializationResult) MaterializationSummary {
	return MaterializationSummary{
		Observed:          batchCounts(result.Observed),
		MetadataTouched:   BatchCounts{},
		Persisted:         batchCounts(result.Persisted),
		MetadataOnly:      batchCounts(result.MetadataOnly),
		DefinitionChanged: changeSetCounts(result.DefinitionChanged),
	}
}

// newStructuralChangeSet allocates a change-set container for one materialization pass.
func newStructuralChangeSet() structuralChangeSet {
	return structuralChangeSet{
		BlockIDs:   make(map[string]struct{}),
		PackageIDs: make(map[string]struct{}),
		ProjectIDs: make(map[string]struct{}),
	}
}

// allDefinitionChanged marks every observed node as directly changed for first-ingest bootstraps.
func allDefinitionChanged(batch core.StructuralBatch) structuralChangeSet {
	changes := newStructuralChangeSet()
	for _, block := range batch.Blocks {
		changes.addBlock(block.ID)
	}
	for _, pkg := range batch.Packages {
		changes.addPackage(pkg.ID)
	}
	for _, project := range batch.Projects {
		changes.addProject(project.ID)
	}
	return changes
}

// batchCounts converts a structural batch into row counts by node kind.
func batchCounts(batch core.StructuralBatch) BatchCounts {
	return BatchCounts{
		Blocks:   len(batch.Blocks),
		Packages: len(batch.Packages),
		Projects: len(batch.Projects),
	}
}

// changeSetCounts converts direct definition-change sets into row counts by node kind.
func changeSetCounts(changes structuralChangeSet) BatchCounts {
	return BatchCounts{
		Blocks:   len(changes.BlockIDs),
		Packages: len(changes.PackageIDs),
		Projects: len(changes.ProjectIDs),
	}
}

// subtractBatchCounts subtracts right from left and clamps negative values to zero.
func subtractBatchCounts(left, right BatchCounts) BatchCounts {
	return BatchCounts{
		Blocks:   max(left.Blocks-right.Blocks, 0),
		Packages: max(left.Packages-right.Packages, 0),
		Projects: max(left.Projects-right.Projects, 0),
	}
}

// addBlock records a directly changed block ID.
func (s structuralChangeSet) addBlock(id string) {
	id = strings.TrimSpace(id)
	if id == "" {
		return
	}
	s.BlockIDs[id] = struct{}{}
}

// addPackage records a directly changed package ID.
func (s structuralChangeSet) addPackage(id string) {
	id = strings.TrimSpace(id)
	if id == "" {
		return
	}
	s.PackageIDs[id] = struct{}{}
}

// addProject records a directly changed project ID.
func (s structuralChangeSet) addProject(id string) {
	id = strings.TrimSpace(id)
	if id == "" {
		return
	}
	s.ProjectIDs[id] = struct{}{}
}

// newStructuralBatchIndex builds lookup maps used during materialization.
func newStructuralBatchIndex(batch core.StructuralBatch) structuralBatchIndex {
	index := structuralBatchIndex{
		Blocks:                     make(map[string]core.Block, len(batch.Blocks)),
		Packages:                   make(map[string]core.Package, len(batch.Packages)),
		Projects:                   make(map[string]core.Project, len(batch.Projects)),
		ParentsByChild:             make(map[string][]string),
		ReverseDependsByTarget:     make(map[string][]string),
		ReverseDefinesByTarget:     make(map[string][]string),
		ReversePackageDepsByTarget: make(map[string][]string),
	}
	for _, block := range batch.Blocks {
		index.Blocks[block.ID] = block
	}
	for _, pkg := range batch.Packages {
		index.Packages[pkg.ID] = pkg
	}
	for _, project := range batch.Projects {
		index.Projects[project.ID] = project
	}
	for _, edge := range batch.ContainsEdges {
		childID := strings.TrimSpace(edge.ChildID)
		parentID := strings.TrimSpace(edge.ParentID)
		if childID == "" || parentID == "" {
			continue
		}
		index.ParentsByChild[childID] = append(index.ParentsByChild[childID], parentID)
	}
	for _, dep := range batch.BlockDependencies {
		sourceID := strings.TrimSpace(dep.FromID)
		targetID := strings.TrimSpace(dep.ToID)
		if sourceID == "" || targetID == "" {
			continue
		}
		index.ReverseDependsByTarget[targetID] = append(index.ReverseDependsByTarget[targetID], sourceID)
	}
	for _, edge := range batch.DefinesValueEdges {
		sourceID := strings.TrimSpace(edge.FromID)
		targetID := strings.TrimSpace(edge.ToID)
		if sourceID == "" || targetID == "" {
			continue
		}
		index.ReverseDefinesByTarget[targetID] = append(index.ReverseDefinesByTarget[targetID], sourceID)
	}
	for _, dep := range batch.PackageDependencies {
		sourceID := strings.TrimSpace(dep.FromID)
		targetID := strings.TrimSpace(dep.ToID)
		if sourceID == "" || targetID == "" {
			continue
		}
		index.ReversePackageDepsByTarget[targetID] = append(index.ReversePackageDepsByTarget[targetID], sourceID)
	}
	for childID, parents := range index.ParentsByChild {
		index.ParentsByChild[childID] = uniqueSortedStrings(parents)
	}
	for targetID, sources := range index.ReverseDependsByTarget {
		index.ReverseDependsByTarget[targetID] = uniqueSortedStrings(sources)
	}
	for targetID, sources := range index.ReverseDefinesByTarget {
		index.ReverseDefinesByTarget[targetID] = uniqueSortedStrings(sources)
	}
	for targetID, sources := range index.ReversePackageDepsByTarget {
		index.ReversePackageDepsByTarget[targetID] = uniqueSortedStrings(sources)
	}
	return index
}

// blockDefinitionEqual reports whether a block's own structural state matches the current open row.
func blockDefinitionEqual(current core.Block, prior core.Block, currentIndex structuralBatchIndex, priorIndex structuralBatchIndex) bool {
	return reflect.DeepEqual(normalizeComparableBlock(current, currentIndex), normalizeComparableBlock(prior, priorIndex))
}

// packageDefinitionEqual reports whether a package's own structural state matches the current open row.
func packageDefinitionEqual(current core.Package, prior core.Package, currentIndex structuralBatchIndex, priorIndex structuralBatchIndex) bool {
	return reflect.DeepEqual(normalizeComparablePackage(current, currentIndex), normalizeComparablePackage(prior, priorIndex))
}

// projectDefinitionEqual reports whether a project's own structural state matches the current open row.
func projectDefinitionEqual(current core.Project, prior core.Project) bool {
	return reflect.DeepEqual(normalizeComparableProject(current), normalizeComparableProject(prior))
}

// propagateBoundedStructuralImpact widens direct definition changes to one-hop owners plus container chains.
func propagateBoundedStructuralImpact(index structuralBatchIndex, changes structuralChangeSet, impactedBlocks map[string]struct{}, impactedPackages map[string]struct{}, impactedProjects map[string]struct{}) {
	for targetID := range changes.BlockIDs {
		for _, sourceID := range index.ReverseDependsByTarget[targetID] {
			addImpactID(sourceID, index, impactedBlocks, impactedPackages, impactedProjects)
		}
		for _, sourceID := range index.ReverseDefinesByTarget[targetID] {
			addImpactID(sourceID, index, impactedBlocks, impactedPackages, impactedProjects)
		}
	}
	for targetID := range changes.PackageIDs {
		for _, sourceID := range index.ReversePackageDepsByTarget[targetID] {
			addImpactID(sourceID, index, impactedBlocks, impactedPackages, impactedProjects)
		}
	}
	propagateContainerImpact(index, impactedBlocks, impactedPackages, impactedProjects)
}

// propagateContainerImpact reopens the direct container chain for impacted blocks and packages.
func propagateContainerImpact(index structuralBatchIndex, impactedBlocks map[string]struct{}, impactedPackages map[string]struct{}, impactedProjects map[string]struct{}) {
	for changed := true; changed; {
		changed = false
		for childID := range impactedBlocks {
			for _, parentID := range index.ParentsByChild[childID] {
				if addImpactID(parentID, index, impactedBlocks, impactedPackages, impactedProjects) {
					changed = true
				}
			}
		}
		for childID := range impactedPackages {
			for _, parentID := range index.ParentsByChild[childID] {
				if addImpactID(parentID, index, impactedBlocks, impactedPackages, impactedProjects) {
					changed = true
				}
			}
		}
	}
}

// addImpactID adds one node to the correct impacted set when present in the current batch.
func addImpactID(id string, index structuralBatchIndex, impactedBlocks map[string]struct{}, impactedPackages map[string]struct{}, impactedProjects map[string]struct{}) bool {
	id = strings.TrimSpace(id)
	if id == "" {
		return false
	}
	if _, ok := index.Blocks[id]; ok {
		if _, seen := impactedBlocks[id]; seen {
			return false
		}
		impactedBlocks[id] = struct{}{}
		return true
	}
	if _, ok := index.Packages[id]; ok {
		if _, seen := impactedPackages[id]; seen {
			return false
		}
		impactedPackages[id] = struct{}{}
		return true
	}
	if _, ok := index.Projects[id]; ok {
		if _, seen := impactedProjects[id]; seen {
			return false
		}
		impactedProjects[id] = struct{}{}
		return true
	}
	return false
}

// filterStructuralBatch returns only the impacted rows and the outgoing edges owned by those rows.
func filterStructuralBatch(observed core.StructuralBatch, impactedBlocks map[string]struct{}, impactedPackages map[string]struct{}, impactedProjects map[string]struct{}) core.StructuralBatch {
	filtered := core.StructuralBatch{}
	for _, project := range observed.Projects {
		if _, ok := impactedProjects[project.ID]; ok {
			filtered.Projects = append(filtered.Projects, project)
		}
	}
	for _, pkg := range observed.Packages {
		if _, ok := impactedPackages[pkg.ID]; ok {
			filtered.Packages = append(filtered.Packages, pkg)
		}
	}
	for _, block := range observed.Blocks {
		if _, ok := impactedBlocks[block.ID]; ok {
			filtered.Blocks = append(filtered.Blocks, block)
		}
	}
	for _, edge := range observed.ContainsEdges {
		if sourceImpacted(edge.ParentID, impactedBlocks, impactedPackages, impactedProjects) {
			filtered.ContainsEdges = append(filtered.ContainsEdges, edge)
		}
	}
	for _, dep := range observed.BlockDependencies {
		if _, ok := impactedBlocks[dep.FromID]; ok {
			filtered.BlockDependencies = append(filtered.BlockDependencies, dep)
		}
	}
	for _, edge := range observed.DefinesValueEdges {
		if _, ok := impactedBlocks[edge.FromID]; ok {
			filtered.DefinesValueEdges = append(filtered.DefinesValueEdges, edge)
		}
	}
	for _, dep := range observed.PackageDependencies {
		if _, ok := impactedPackages[dep.FromID]; ok {
			filtered.PackageDependencies = append(filtered.PackageDependencies, dep)
		}
	}
	return filtered
}

// metadataOnlyStructuralBatch returns the observed rows that stay open and only need metadata touch.
func metadataOnlyStructuralBatch(observed core.StructuralBatch, persisted core.StructuralBatch) core.StructuralBatch {
	if len(observed.Blocks)+len(observed.Packages)+len(observed.Projects) == 0 {
		return core.StructuralBatch{}
	}
	persistedBlocks := make(map[string]struct{}, len(persisted.Blocks))
	persistedPackages := make(map[string]struct{}, len(persisted.Packages))
	persistedProjects := make(map[string]struct{}, len(persisted.Projects))
	for _, block := range persisted.Blocks {
		persistedBlocks[block.ID] = struct{}{}
	}
	for _, pkg := range persisted.Packages {
		persistedPackages[pkg.ID] = struct{}{}
	}
	for _, project := range persisted.Projects {
		persistedProjects[project.ID] = struct{}{}
	}
	metadataOnly := core.StructuralBatch{}
	for _, project := range observed.Projects {
		if _, ok := persistedProjects[project.ID]; ok {
			continue
		}
		metadataOnly.Projects = append(metadataOnly.Projects, project)
	}
	for _, pkg := range observed.Packages {
		if _, ok := persistedPackages[pkg.ID]; ok {
			continue
		}
		metadataOnly.Packages = append(metadataOnly.Packages, pkg)
	}
	for _, block := range observed.Blocks {
		if _, ok := persistedBlocks[block.ID]; ok {
			continue
		}
		metadataOnly.Blocks = append(metadataOnly.Blocks, block)
	}
	return metadataOnly
}

// sourceImpacted reports whether the edge owner is being rewritten this snapshot.
func sourceImpacted(id string, impactedBlocks map[string]struct{}, impactedPackages map[string]struct{}, impactedProjects map[string]struct{}) bool {
	id = strings.TrimSpace(id)
	if id == "" {
		return false
	}
	if _, ok := impactedBlocks[id]; ok {
		return true
	}
	if _, ok := impactedPackages[id]; ok {
		return true
	}
	if _, ok := impactedProjects[id]; ok {
		return true
	}
	return false
}

// comparableProject captures project fields that reflect the project's own definition.
type comparableProject struct {
	GoVersion               string
	Docstring               string
	SummaryContextIDs       []string
	SummaryChildContextIDs  []string
	SummaryDepProjectIDs    []string
	SummaryDepPackageIDs    []string
	SummaryDepStdlibIDs     []string
	SummaryDepThirdPartyIDs []string
}

// comparablePackage captures package fields that reflect the package's own definition.
type comparablePackage struct {
	ParentID                string
	Build                   core.BuildLabels
	Internal                bool
	IsTest                  bool
	Docstring               string
	PackageDeps             []string
	SummaryContextIDs       []string
	SummaryChildContextIDs  []string
	SummaryDepProjectIDs    []string
	SummaryDepPackageIDs    []string
	SummaryDepStdlibIDs     []string
	SummaryDepThirdPartyIDs []string
}

// comparableBlock captures block fields that reflect the block's own definition.
type comparableBlock struct {
	ParentID                string
	Kind                    core.BlockKind
	Visibility              core.Visibility
	FilePath                string
	ReceiverTypeID          string
	Internal                bool
	Build                   core.BuildLabels
	IsTest                  bool
	Content                 string
	Docstring               string
	SummaryContextIDs       []string
	SummaryChildContextIDs  []string
	SummaryDepProjectIDs    []string
	SummaryDepPackageIDs    []string
	SummaryDepStdlibIDs     []string
	SummaryDepThirdPartyIDs []string
}

// normalizeComparableProject produces a project compare payload with trimmed values.
func normalizeComparableProject(project core.Project) comparableProject {
	return comparableProject{
		GoVersion:               strings.TrimSpace(project.GoVersion),
		Docstring:               strings.TrimSpace(project.Docstring),
		SummaryContextIDs:       uniqueSortedStrings(project.SummaryContextIDs),
		SummaryChildContextIDs:  uniqueSortedStrings(project.SummaryChildContextIDs),
		SummaryDepProjectIDs:    uniqueSortedStrings(project.SummaryDepProjectIDs),
		SummaryDepPackageIDs:    uniqueSortedStrings(project.SummaryDepPackageIDs),
		SummaryDepStdlibIDs:     uniqueSortedStrings(project.SummaryDepStdlibIDs),
		SummaryDepThirdPartyIDs: uniqueSortedStrings(project.SummaryDepThirdPartyIDs),
	}
}

// normalizeComparablePackage produces a package compare payload with canonical ordering.
func normalizeComparablePackage(pkg core.Package, index structuralBatchIndex) comparablePackage {
	_ = index
	return comparablePackage{
		ParentID:                strings.TrimSpace(pkg.ParentID),
		Build:                   normalizeBuildLabels(pkg.Build),
		Internal:                pkg.Internal,
		IsTest:                  pkg.IsTest,
		Docstring:               strings.TrimSpace(pkg.Docstring),
		PackageDeps:             packageDependencyKeys(pkg.DepsPackage, pkg.DepsPackageVersions),
		SummaryContextIDs:       uniqueSortedStrings(pkg.SummaryContextIDs),
		SummaryChildContextIDs:  uniqueSortedStrings(pkg.SummaryChildContextIDs),
		SummaryDepProjectIDs:    uniqueSortedStrings(pkg.SummaryDepProjectIDs),
		SummaryDepPackageIDs:    uniqueSortedStrings(pkg.SummaryDepPackageIDs),
		SummaryDepStdlibIDs:     uniqueSortedStrings(pkg.SummaryDepStdlibIDs),
		SummaryDepThirdPartyIDs: uniqueSortedStrings(pkg.SummaryDepThirdPartyIDs),
	}
}

// normalizeComparableBlock produces a block compare payload with canonical ordering.
func normalizeComparableBlock(block core.Block, index structuralBatchIndex) comparableBlock {
	_ = index
	return comparableBlock{
		ParentID:                strings.TrimSpace(block.ParentID),
		Kind:                    block.Kind,
		Visibility:              block.Visibility,
		FilePath:                strings.TrimSpace(block.FilePath),
		ReceiverTypeID:          strings.TrimSpace(block.ReceiverTypeID),
		Internal:                block.Internal,
		Build:                   normalizeBuildLabels(block.Build),
		IsTest:                  block.IsTest,
		Content:                 block.Content,
		Docstring:               strings.TrimSpace(block.Docstring),
		SummaryContextIDs:       uniqueSortedStrings(block.SummaryContextIDs),
		SummaryChildContextIDs:  uniqueSortedStrings(block.SummaryChildContextIDs),
		SummaryDepProjectIDs:    uniqueSortedStrings(block.SummaryDepProjectIDs),
		SummaryDepPackageIDs:    uniqueSortedStrings(block.SummaryDepPackageIDs),
		SummaryDepStdlibIDs:     uniqueSortedStrings(block.SummaryDepStdlibIDs),
		SummaryDepThirdPartyIDs: uniqueSortedStrings(block.SummaryDepThirdPartyIDs),
	}
}

// normalizeBuildLabels sorts and deduplicates build-constraint labels.
func normalizeBuildLabels(build core.BuildLabels) core.BuildLabels {
	return core.BuildLabels{
		Goos:   uniqueSortedStrings(build.Goos),
		Goarch: uniqueSortedStrings(build.Goarch),
		Tags:   uniqueSortedStrings(build.Tags),
	}
}

// packageDependencyKeys renders package dependency metadata into a stable comparable key list.
func packageDependencyKeys(ids []string, versions map[string]string) []string {
	if len(ids) == 0 {
		return nil
	}
	keys := make([]string, 0, len(ids))
	for _, id := range ids {
		id = strings.TrimSpace(id)
		if id == "" {
			continue
		}
		keys = append(keys, id+"|"+strings.TrimSpace(versions[id]))
	}
	return uniqueSortedStrings(keys)
}

// uniqueSortedStrings trims, deduplicates, and sorts a string slice.
func uniqueSortedStrings(values []string) []string {
	if len(values) == 0 {
		return nil
	}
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
	if len(unique) == 0 {
		return nil
	}
	sort.Strings(unique)
	return unique
}
