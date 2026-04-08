// Package structural orchestrates structural ingest for code.
package structural

import (
	"sort"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// summaryContextSelection carries the normalized selected context persisted on one structural node.
type summaryContextSelection struct {
	Merged        []string
	Children      []string
	DepProject    []string
	DepPackage    []string
	DepStdlib     []string
	DepThirdParty []string
}

// assignSummaryContextMetadata computes the selected summary context from existing structural truth.
func assignSummaryContextMetadata(projects map[string]core.Project, packages map[string]core.Package, blocks map[string]core.Block) {
	for id, project := range projects {
		applyProjectSummaryContext(&project, selectProjectSummaryContext(project))
		projects[id] = project
	}
	for id, pkg := range packages {
		applyPackageSummaryContext(&pkg, selectPackageSummaryContext(pkg, packages, blocks))
		packages[id] = pkg
	}
	blockSelections := selectBlockSummaryContext(blocks)
	for id, block := range blocks {
		applyBlockSummaryContext(&block, blockSelections[id])
		blocks[id] = block
	}
}

// selectProjectSummaryContext keeps direct child package truth as the current project summary context.
func selectProjectSummaryContext(project core.Project) summaryContextSelection {
	children := uniqueSortedStrings(project.ContainsIDs)
	return summaryContextSelection{
		Merged:   append([]string(nil), children...),
		Children: children,
	}
}

// selectPackageSummaryContext filters package children and package deps by summary-context eligibility policy.
func selectPackageSummaryContext(pkg core.Package, packages map[string]core.Package, blocks map[string]core.Block) summaryContextSelection {
	children := make([]string, 0, len(pkg.ContainsIDs))
	for _, childID := range uniqueSortedStrings(pkg.ContainsIDs) {
		child, ok := blocks[childID]
		if !ok {
			continue
		}
		if !packageAllowsBlockSummaryContext(pkg, child) {
			continue
		}
		children = append(children, childID)
	}
	depPackages := make([]string, 0, len(pkg.DepsPackage))
	for _, depID := range uniqueSortedStrings(pkg.DepsPackage) {
		if depPkg, ok := packages[depID]; ok && !packageAllowsPackageSummaryContext(pkg, depPkg) {
			continue
		}
		depPackages = append(depPackages, depID)
	}
	return summaryContextSelection{
		Merged:     uniqueSortedStrings(append(append([]string(nil), children...), depPackages...)),
		Children:   children,
		DepPackage: depPackages,
	}
}

// packageAllowsBlockSummaryContext reports whether a child block is eligible summary context for a package node.
func packageAllowsBlockSummaryContext(pkg core.Package, block core.Block) bool {
	if block.IsTest && !pkg.IsTest {
		return false
	}
	if block.Visibility == core.VisibilityPrivate && !pkg.Internal && !pkg.IsTest {
		return false
	}
	return true
}

// packageAllowsPackageSummaryContext reports whether one package dependency is eligible summary context for another package.
func packageAllowsPackageSummaryContext(pkg core.Package, dep core.Package) bool {
	if dep.IsTest && !pkg.IsTest {
		return false
	}
	if dep.Internal && !pkg.Internal && !pkg.IsTest {
		return false
	}
	return true
}

// selectBlockSummaryContext preserves block-group normalization semantics while filtering test-only context.
func selectBlockSummaryContext(blocks map[string]core.Block) map[string]summaryContextSelection {
	selections := make(map[string]summaryContextSelection, len(blocks))
	if len(blocks) == 0 {
		return selections
	}
	taskIDs := make(map[string]struct{}, len(blocks))
	parentByID := make(map[string]string, len(blocks))
	depGraph := make(map[string][]string, len(blocks))
	type group struct {
		ID       string
		BlockIDs []string
		Blocks   []core.Block
	}
	groups := make(map[string]*group)
	workByBlockID := make(map[string]string, len(blocks))
	for id := range blocks {
		taskIDs[id] = struct{}{}
	}
	for id, block := range blocks {
		if parentID := strings.TrimSpace(block.ParentID); parentID != "" {
			if _, ok := blocks[parentID]; ok {
				parentByID[id] = parentID
			}
		}
		depGraph[id] = blockProjectDepGraph(block, taskIDs)
		sccID := strings.TrimSpace(block.SCCID)
		if sccID == "" {
			sccID = "solo:" + id
		}
		workID := "scc:" + sccID
		current := groups[workID]
		if current == nil {
			current = &group{ID: workID}
			groups[workID] = current
		}
		current.BlockIDs = append(current.BlockIDs, id)
		current.Blocks = append(current.Blocks, block)
		workByBlockID[id] = workID
	}
	ancestorCache := make(map[string]map[string]struct{}, len(blocks))
	for _, group := range groups {
		sort.Strings(group.BlockIDs)
		sort.Slice(group.Blocks, func(i, j int) bool {
			return group.Blocks[i].ID < group.Blocks[j].ID
		})
		allowTestContext := blockGroupAllowsTestContext(group.Blocks)
		children, depProject := buildBlockGroupSummaryContextSets(group.Blocks, workByBlockID, taskIDs, group.ID, parentByID, depGraph, ancestorCache, blocks, allowTestContext)
		depStdlib, depThirdParty := buildBlockExternalSummaryContext(group.Blocks, depProject, blocks, allowTestContext)
		selection := summaryContextSelection{
			Merged:        uniqueSortedStrings(append(append([]string(nil), children...), depProject...)),
			Children:      children,
			DepProject:    depProject,
			DepStdlib:     depStdlib,
			DepThirdParty: depThirdParty,
		}
		for _, id := range group.BlockIDs {
			selections[id] = selection
		}
	}
	return selections
}

// blockProjectDepGraph normalizes one block's same-artifact dependency adjacency.
func blockProjectDepGraph(block core.Block, taskIDs map[string]struct{}) []string {
	seen := make(map[string]struct{}, len(block.DepsProject))
	for _, depID := range block.DepsProject {
		depID = strings.TrimSpace(depID)
		if depID == "" {
			continue
		}
		if _, ok := taskIDs[depID]; !ok {
			continue
		}
		seen[depID] = struct{}{}
	}
	return sortedKeys(seen)
}

// blockGroupAllowsTestContext permits test-only context only when every block in the shared work item is test-scoped.
func blockGroupAllowsTestContext(blocks []core.Block) bool {
	if len(blocks) == 0 {
		return false
	}
	for _, block := range blocks {
		if !block.IsTest {
			return false
		}
	}
	return true
}

// buildBlockGroupSummaryContextSets collects child and same-artifact dependency IDs that stay outside the SCC work item.
func buildBlockGroupSummaryContextSets(blocks []core.Block, blockWorkByID map[string]string, taskIDs map[string]struct{}, workID string, parentByID map[string]string, depGraph map[string][]string, ancestorCache map[string]map[string]struct{}, blockIndex map[string]core.Block, allowTestContext bool) ([]string, []string) {
	deps := make(map[string]struct{})
	children := make(map[string]struct{})
	for _, block := range blocks {
		ancestors := structuralAncestorsForNode(parentByID, block.ID, ancestorCache)
		for _, depID := range block.DepsProject {
			if _, ok := taskIDs[depID]; !ok {
				continue
			}
			depBlock, ok := blockIndex[depID]
			if !ok {
				continue
			}
			if depBlock.IsTest && !allowTestContext {
				continue
			}
			if structuralIsAncestor(parentByID, depID, block.ID) {
				continue
			}
			if structuralDepReachesAnyAncestor(depID, ancestors, depGraph) {
				continue
			}
			if blockWorkByID[depID] != workID {
				deps[depID] = struct{}{}
			}
		}
		for _, childID := range block.ContainsIDs {
			if _, ok := taskIDs[childID]; !ok {
				continue
			}
			childBlock, ok := blockIndex[childID]
			if !ok {
				continue
			}
			if childBlock.IsTest && !allowTestContext {
				continue
			}
			if blockWorkByID[childID] != workID {
				children[childID] = struct{}{}
			}
		}
	}
	return sortedKeys(children), sortedKeys(deps)
}

// buildBlockExternalSummaryContext expands selected block context into split stdlib and third-party source fields.
func buildBlockExternalSummaryContext(group []core.Block, depProject []string, blocks map[string]core.Block, allowTestContext bool) ([]string, []string) {
	stdlib := make(map[string]struct{})
	thirdParty := make(map[string]struct{})
	for _, block := range group {
		addBlockExternalSummaryContext(stdlib, thirdParty, block)
	}
	for _, depID := range depProject {
		dep, ok := blocks[depID]
		if !ok {
			continue
		}
		if dep.IsTest && !allowTestContext {
			continue
		}
		addBlockExternalSummaryContext(stdlib, thirdParty, dep)
	}
	return sortedKeys(stdlib), sortedKeys(thirdParty)
}

// addBlockExternalSummaryContext merges one block's external dependency truth into the selected summary-context sets.
func addBlockExternalSummaryContext(stdlib map[string]struct{}, thirdParty map[string]struct{}, block core.Block) {
	for _, dep := range uniqueSortedStrings(block.DepsStdlib) {
		stdlib[dep] = struct{}{}
	}
	for _, dep := range uniqueSortedStrings(block.DepsThirdParty) {
		thirdParty[dep] = struct{}{}
	}
}

// structuralAncestorsForNode resolves and caches the lexical ancestor set for one block ID.
func structuralAncestorsForNode(parentByID map[string]string, nodeID string, cache map[string]map[string]struct{}) map[string]struct{} {
	if cached, ok := cache[nodeID]; ok {
		return cached
	}
	ancestors := make(map[string]struct{})
	current := nodeID
	for {
		parent, ok := parentByID[current]
		if !ok || parent == "" {
			break
		}
		if _, seen := ancestors[parent]; seen {
			break
		}
		ancestors[parent] = struct{}{}
		current = parent
	}
	cache[nodeID] = ancestors
	return ancestors
}

// structuralIsAncestor reports whether ancestorID appears in the lexical parent chain for nodeID.
func structuralIsAncestor(parentByID map[string]string, ancestorID, nodeID string) bool {
	current := nodeID
	for {
		parent, ok := parentByID[current]
		if !ok || parent == "" {
			return false
		}
		if parent == ancestorID {
			return true
		}
		current = parent
	}
}

// structuralDepReachesAnyAncestor reports whether a dependency can reach a lexical ancestor via same-artifact deps.
func structuralDepReachesAnyAncestor(depID string, ancestors map[string]struct{}, depGraph map[string][]string) bool {
	if depID == "" || len(ancestors) == 0 {
		return false
	}
	stack := []string{depID}
	visited := make(map[string]struct{})
	for len(stack) > 0 {
		last := len(stack) - 1
		current := stack[last]
		stack = stack[:last]
		if _, ok := visited[current]; ok {
			continue
		}
		visited[current] = struct{}{}
		if _, ok := ancestors[current]; ok {
			return true
		}
		for _, dep := range depGraph[current] {
			if _, ok := visited[dep]; ok {
				continue
			}
			stack = append(stack, dep)
		}
	}
	return false
}

// applyProjectSummaryContext copies one selected context payload onto a project row.
func applyProjectSummaryContext(project *core.Project, selection summaryContextSelection) {
	if project == nil {
		return
	}
	project.SummaryContextIDs = append([]string(nil), selection.Merged...)
	project.SummaryChildContextIDs = append([]string(nil), selection.Children...)
	project.SummaryDepProjectIDs = append([]string(nil), selection.DepProject...)
	project.SummaryDepPackageIDs = append([]string(nil), selection.DepPackage...)
	project.SummaryDepStdlibIDs = append([]string(nil), selection.DepStdlib...)
	project.SummaryDepThirdPartyIDs = append([]string(nil), selection.DepThirdParty...)
}

// applyPackageSummaryContext copies one selected context payload onto a package row.
func applyPackageSummaryContext(pkg *core.Package, selection summaryContextSelection) {
	if pkg == nil {
		return
	}
	pkg.SummaryContextIDs = append([]string(nil), selection.Merged...)
	pkg.SummaryChildContextIDs = append([]string(nil), selection.Children...)
	pkg.SummaryDepProjectIDs = append([]string(nil), selection.DepProject...)
	pkg.SummaryDepPackageIDs = append([]string(nil), selection.DepPackage...)
	pkg.SummaryDepStdlibIDs = append([]string(nil), selection.DepStdlib...)
	pkg.SummaryDepThirdPartyIDs = append([]string(nil), selection.DepThirdParty...)
}

// applyBlockSummaryContext copies one selected context payload onto a block row.
func applyBlockSummaryContext(block *core.Block, selection summaryContextSelection) {
	if block == nil {
		return
	}
	block.SummaryContextIDs = append([]string(nil), selection.Merged...)
	block.SummaryChildContextIDs = append([]string(nil), selection.Children...)
	block.SummaryDepProjectIDs = append([]string(nil), selection.DepProject...)
	block.SummaryDepPackageIDs = append([]string(nil), selection.DepPackage...)
	block.SummaryDepStdlibIDs = append([]string(nil), selection.DepStdlib...)
	block.SummaryDepThirdPartyIDs = append([]string(nil), selection.DepThirdParty...)
}

// logSummaryContextSelections emits structural selected-vs-candidate counts for later operator proof.
func logSummaryContextSelections(logger ports.Logger, artifactRef core.ArtifactRef, runID string, projects map[string]core.Project, packages map[string]core.Package, blocks map[string]core.Block) {
	if logger == nil {
		return
	}
	projectIDs := sortedKeysFromProjects(projects)
	for _, id := range projectIDs {
		project := projects[id]
		logger.Debug(
			"structural summary context selected",
			"artifact_ref", artifactRef.String(),
			"run_id", runID,
			"node_type", core.EnrichmentNodeProject,
			"node_id", project.ID,
			"candidate_child_context_ids", len(project.ContainsIDs),
			"candidate_dependency_context_ids", 0,
			"candidate_context_ids", len(project.ContainsIDs),
			"selected_summary_context_ids", len(project.SummaryContextIDs),
			"selected_child_context_ids", len(project.SummaryChildContextIDs),
			"selected_dependency_context_ids", len(project.SummaryDepPackageIDs),
			"candidate_external_doc_stdlib_ids", 0,
			"candidate_external_doc_third_party_ids", 0,
			"selected_external_doc_stdlib_ids", len(project.SummaryDepStdlibIDs),
			"selected_external_doc_third_party_ids", len(project.SummaryDepThirdPartyIDs),
		)
	}
	packageIDs := sortedKeysFromPackages(packages)
	for _, id := range packageIDs {
		pkg := packages[id]
		logger.Debug(
			"structural summary context selected",
			"artifact_ref", artifactRef.String(),
			"run_id", runID,
			"node_type", core.EnrichmentNodePackage,
			"node_id", pkg.ID,
			"candidate_child_context_ids", len(pkg.ContainsIDs),
			"candidate_dependency_context_ids", len(pkg.DepsPackage),
			"candidate_context_ids", len(pkg.ContainsIDs)+len(pkg.DepsPackage),
			"selected_summary_context_ids", len(pkg.SummaryContextIDs),
			"selected_child_context_ids", len(pkg.SummaryChildContextIDs),
			"selected_dependency_context_ids", len(pkg.SummaryDepPackageIDs),
			"candidate_external_doc_stdlib_ids", 0,
			"candidate_external_doc_third_party_ids", 0,
			"selected_external_doc_stdlib_ids", len(pkg.SummaryDepStdlibIDs),
			"selected_external_doc_third_party_ids", len(pkg.SummaryDepThirdPartyIDs),
		)
	}
	blockIDs := sortedKeysFromBlocks(blocks)
	for _, id := range blockIDs {
		block := blocks[id]
		logger.Debug(
			"structural summary context selected",
			"artifact_ref", artifactRef.String(),
			"run_id", runID,
			"node_type", core.EnrichmentNodeBlock,
			"node_id", block.ID,
			"block_kind", block.Kind,
			"candidate_child_context_ids", len(block.ContainsIDs),
			"candidate_dependency_context_ids", len(block.DepsProject),
			"candidate_context_ids", len(block.ContainsIDs)+len(block.DepsProject),
			"selected_summary_context_ids", len(block.SummaryContextIDs),
			"selected_child_context_ids", len(block.SummaryChildContextIDs),
			"selected_dependency_context_ids", len(block.SummaryDepProjectIDs),
			"candidate_external_doc_stdlib_ids", len(block.DepsStdlib),
			"candidate_external_doc_third_party_ids", len(block.DepsThirdParty),
			"selected_external_doc_stdlib_ids", len(block.SummaryDepStdlibIDs),
			"selected_external_doc_third_party_ids", len(block.SummaryDepThirdPartyIDs),
		)
	}
}

// sortedKeysFromProjects returns stable project IDs for logging.
func sortedKeysFromProjects(projects map[string]core.Project) []string {
	ids := make([]string, 0, len(projects))
	for id := range projects {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	return ids
}

// sortedKeysFromPackages returns stable package IDs for logging.
func sortedKeysFromPackages(packages map[string]core.Package) []string {
	ids := make([]string, 0, len(packages))
	for id := range packages {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	return ids
}

// sortedKeysFromBlocks returns stable block IDs for logging.
func sortedKeysFromBlocks(blocks map[string]core.Block) []string {
	ids := make([]string, 0, len(blocks))
	for id := range blocks {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	return ids
}
