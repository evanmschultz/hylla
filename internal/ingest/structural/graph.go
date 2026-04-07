// Package structural orchestrates structural ingest for code.
package structural

import (
	"crypto/sha256"
	"encoding/hex"
	"sort"
	"strconv"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// assignContainsMetadata fills source-owned logical containment slices on projects, packages, and blocks.
func assignContainsMetadata(projects map[string]core.Project, packages map[string]core.Package, blocks map[string]core.Block, contains map[string]core.ContainsEdge) {
	if len(contains) == 0 {
		return
	}
	childrenByParent := make(map[string][]string)
	for _, edge := range contains {
		parentID := strings.TrimSpace(edge.ParentID)
		childID := strings.TrimSpace(edge.ChildID)
		if parentID == "" || childID == "" {
			continue
		}
		childrenByParent[parentID] = append(childrenByParent[parentID], childID)
	}
	for id, project := range projects {
		project.ContainsIDs = uniqueSortedStrings(childrenByParent[id])
		projects[id] = project
	}
	for id, pkg := range packages {
		pkg.ContainsIDs = uniqueSortedStrings(childrenByParent[id])
		packages[id] = pkg
	}
	for id, block := range blocks {
		block.ContainsIDs = uniqueSortedStrings(childrenByParent[id])
		blocks[id] = block
	}
}

// assignPackageDependencyMetadata fills package-level logical dependency slices and version maps.
func assignPackageDependencyMetadata(packages map[string]core.Package, deps map[string]core.PackageDependencyEdge) {
	if len(packages) == 0 {
		return
	}
	depsBySource := make(map[string]map[string]string, len(packages))
	for _, dep := range deps {
		fromID := strings.TrimSpace(dep.FromID)
		toID := strings.TrimSpace(dep.ToID)
		if fromID == "" || toID == "" {
			continue
		}
		if _, ok := packages[fromID]; !ok {
			continue
		}
		if depsBySource[fromID] == nil {
			depsBySource[fromID] = make(map[string]string)
		}
		depsBySource[fromID][toID] = strings.TrimSpace(dep.ModuleVersion)
	}
	for id, pkg := range packages {
		versionMap := depsBySource[id]
		pkg.DepsPackage = sortedStringMapKeys(versionMap)
		if len(versionMap) == 0 {
			pkg.DepsPackageVersions = nil
		} else {
			pkg.DepsPackageVersions = cloneStringMap(versionMap)
		}
		packages[id] = pkg
	}
}

// assignDependencyMetadata fills dependency slices, relation maps, and version maps on blocks.
func assignDependencyMetadata(
	blocks map[string]core.Block,
	deps map[string]core.DependencyEdge,
	projectRelations map[string]map[string]map[core.DependencyRelation]struct{},
	externalRelations map[string]map[string]map[core.DependencyRelation]struct{},
	blockPackages map[string]string,
	packages map[string]core.Package,
	moduleVersions map[string]map[string]string,
	packageGoVersion map[string]string,
) {
	projectDeps := make(map[string]map[string]struct{}, len(blocks))
	for _, dep := range deps {
		if _, ok := blocks[dep.FromID]; !ok {
			continue
		}
		if _, ok := blocks[dep.ToID]; !ok {
			continue
		}
		if projectDeps[dep.FromID] == nil {
			projectDeps[dep.FromID] = make(map[string]struct{})
		}
		projectDeps[dep.FromID][dep.ToID] = struct{}{}
	}

	for id, block := range blocks {
		block.DepsProject = sortedKeys(projectDeps[id])
		block.DependsOnIDs = sortedKeys(projectDeps[id])
		block.DependencyRelationsProject = normalizeRelationMap(projectRelations[id], projectDeps[id])
		pkgID := blockPackages[id]
		modulePath := packages[pkgID].ModulePath
		goVersion := packageGoVersion[pkgID]
		block.GoVersion = goVersion
		moduleDeps := moduleVersions[modulePath]

		stdlib := make(map[string]struct{})
		thirdParty := make(map[string]struct{})
		stdlibVersions := make(map[string]string)
		thirdPartyVersions := make(map[string]string)
		stdlibRelationSets := make(map[string]map[core.DependencyRelation]struct{})
		thirdPartyRelationSets := make(map[string]map[core.DependencyRelation]struct{})
		for imp, rels := range externalRelations[id] {
			switch classifyImportPath(imp, modulePath) {
			case importStdlib:
				mergeDependencyImportMetadata(stdlib, stdlibVersions, stdlibRelationSets, imp, rels, goVersion, "")
			case importThirdParty:
				version, _ := moduleVersionForImport(imp, moduleDeps)
				mergeDependencyImportMetadata(thirdParty, thirdPartyVersions, thirdPartyRelationSets, imp, rels, "", version)
			case importProject:
				// Project imports are captured by block dependencies.
			}
		}
		for depID := range projectDeps[id] {
			depPkgID := blockPackages[depID]
			depModulePath := packages[depPkgID].ModulePath
			depModuleDeps := moduleVersions[depModulePath]
			depGoVersion := packageGoVersion[depPkgID]
			for imp, depRelations := range externalRelations[depID] {
				mergedRelations := mergeRelationSets(projectRelations[id][depID], depRelations)
				switch classifyImportPath(imp, depModulePath) {
				case importStdlib:
					mergeDependencyImportMetadata(stdlib, stdlibVersions, stdlibRelationSets, imp, mergedRelations, depGoVersion, "")
				case importThirdParty:
					version, _ := moduleVersionForImport(imp, depModuleDeps)
					mergeDependencyImportMetadata(thirdParty, thirdPartyVersions, thirdPartyRelationSets, imp, mergedRelations, "", version)
				case importProject:
					// Project imports are already represented by direct block edges.
				}
			}
		}

		block.DepsStdlib = sortedKeys(stdlib)
		block.DepsThirdParty = sortedKeys(thirdParty)
		if len(stdlibVersions) > 0 {
			block.DepsStdlibVersions = stdlibVersions
		}
		if len(thirdPartyVersions) > 0 {
			block.DepsThirdPartyVersions = thirdPartyVersions
		}
		stdlibRelations := normalizeRelationMap(stdlibRelationSets, stdlib)
		thirdPartyRelations := normalizeRelationMap(thirdPartyRelationSets, thirdParty)
		if len(stdlibRelations) > 0 {
			block.DependencyRelationsStdlib = stdlibRelations
		}
		if len(thirdPartyRelations) > 0 {
			block.DependencyRelationsThirdParty = thirdPartyRelations
		}
		blocks[id] = block
	}
}

// mergeDependencyImportMetadata accumulates one external dependency plus relation metadata into the target sets.
func mergeDependencyImportMetadata(
	deps map[string]struct{},
	versions map[string]string,
	relations map[string]map[core.DependencyRelation]struct{},
	importPath string,
	relationSet map[core.DependencyRelation]struct{},
	goVersion string,
	moduleVersion string,
) {
	importPath = strings.TrimSpace(importPath)
	if importPath == "" {
		return
	}
	deps[importPath] = struct{}{}
	if strings.TrimSpace(goVersion) != "" {
		versions[importPath] = strings.TrimSpace(goVersion)
	}
	if strings.TrimSpace(moduleVersion) != "" {
		versions[importPath] = strings.TrimSpace(moduleVersion)
	}
	relations[importPath] = mergeRelationSets(relations[importPath], relationSet)
}

// mergeRelationSets unions two dependency-relation sets into one stable map.
func mergeRelationSets(left map[core.DependencyRelation]struct{}, right map[core.DependencyRelation]struct{}) map[core.DependencyRelation]struct{} {
	if len(left) == 0 && len(right) == 0 {
		return nil
	}
	merged := make(map[core.DependencyRelation]struct{}, len(left)+len(right))
	for relation := range left {
		merged[relation] = struct{}{}
	}
	for relation := range right {
		merged[relation] = struct{}{}
	}
	return merged
}

// cloneStringMap returns a shallow copy of a string map.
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

// assignSCCAndLevels computes SCC metadata and dependency levels for blocks.
func assignSCCAndLevels(blocks map[string]core.Block, deps map[string]core.DependencyEdge, repoRef core.ArtifactRef, snapshot int64) {
	if len(blocks) == 0 {
		return
	}
	adjacency := buildAdjacency(blocks, deps)
	nodes := sortedMapKeys(adjacency)
	components := tarjanSCC(nodes, adjacency)

	sccIDByNode := make(map[string]string, len(blocks))
	sccSizeByNode := make(map[string]int, len(blocks))
	for _, comp := range components {
		sort.Strings(comp)
		sccID := sccHash(repoRef, snapshot, comp)
		for _, node := range comp {
			sccIDByNode[node] = sccID
			sccSizeByNode[node] = len(comp)
		}
	}

	levelBySCC := computeSCCLevels(adjacency, sccIDByNode)
	for id, block := range blocks {
		block.SCCID = sccIDByNode[id]
		block.SCCSize = sccSizeByNode[id]
		block.Level = levelBySCC[block.SCCID]
		blocks[id] = block
	}
}

// sccHash builds a deterministic SCC identifier scoped to a repo snapshot.
func sccHash(repoRef core.ArtifactRef, snapshot int64, members []string) string {
	parts := []string{
		repoRef.String(),
		strconv.FormatInt(snapshot, 10),
		strings.Join(members, ","),
	}
	sum := sha256.Sum256([]byte(strings.Join(parts, "|")))
	return hex.EncodeToString(sum[:])
}

// buildAdjacency builds an adjacency list for dependency edges within the block set.
func buildAdjacency(blocks map[string]core.Block, deps map[string]core.DependencyEdge) map[string][]string {
	adjacency := make(map[string][]string, len(blocks))
	for id := range blocks {
		adjacency[id] = nil
	}
	for _, dep := range deps {
		if _, ok := blocks[dep.FromID]; !ok {
			continue
		}
		if _, ok := blocks[dep.ToID]; !ok {
			continue
		}
		adjacency[dep.FromID] = appendUnique(adjacency[dep.FromID], dep.ToID)
	}
	for _, edges := range adjacency {
		sort.Strings(edges)
	}
	return adjacency
}

// tarjanSCC computes strongly connected components using Tarjan's algorithm.
func tarjanSCC(nodes []string, adjacency map[string][]string) [][]string {
	var (
		index   int
		stack   []string
		onStack = make(map[string]bool, len(nodes))
		indices = make(map[string]int, len(nodes))
		lowlink = make(map[string]int, len(nodes))
		result  [][]string
	)

	var strongConnect func(string)
	strongConnect = func(node string) {
		indices[node] = index
		lowlink[node] = index
		index++
		stack = append(stack, node)
		onStack[node] = true

		for _, next := range adjacency[node] {
			if _, ok := indices[next]; !ok {
				strongConnect(next)
				lowlink[node] = minInt(lowlink[node], lowlink[next])
			} else if onStack[next] {
				lowlink[node] = minInt(lowlink[node], indices[next])
			}
		}

		if lowlink[node] == indices[node] {
			var component []string
			for {
				n := stack[len(stack)-1]
				stack = stack[:len(stack)-1]
				onStack[n] = false
				component = append(component, n)
				if n == node {
					break
				}
			}
			result = append(result, component)
		}
	}

	for _, node := range nodes {
		if _, ok := indices[node]; !ok {
			strongConnect(node)
		}
	}
	return result
}

// computeSCCLevels assigns levels for SCCs where 0 indicates no outgoing deps.
func computeSCCLevels(adjacency map[string][]string, sccIDByNode map[string]string) map[string]int {
	outgoing := make(map[string]map[string]struct{})
	for from, tos := range adjacency {
		fromSCC := sccIDByNode[from]
		for _, to := range tos {
			toSCC := sccIDByNode[to]
			if fromSCC == "" || toSCC == "" || fromSCC == toSCC {
				continue
			}
			if outgoing[fromSCC] == nil {
				outgoing[fromSCC] = make(map[string]struct{})
			}
			outgoing[fromSCC][toSCC] = struct{}{}
		}
	}

	levels := make(map[string]int)
	var dfs func(string) int
	dfs = func(scc string) int {
		if level, ok := levels[scc]; ok {
			return level
		}
		maxChild := -1
		for dep := range outgoing[scc] {
			depLevel := dfs(dep)
			if depLevel > maxChild {
				maxChild = depLevel
			}
		}
		if maxChild < 0 {
			levels[scc] = 0
		} else {
			levels[scc] = maxChild + 1
		}
		return levels[scc]
	}

	sccs := make(map[string]struct{})
	for _, scc := range sccIDByNode {
		if scc == "" {
			continue
		}
		sccs[scc] = struct{}{}
	}
	for scc := range sccs {
		_ = dfs(scc)
	}
	return levels
}

// importClass labels a dependency for denormalized slicing.
type importClass string

const (
	// importProject indicates a dependency within the current module.
	importProject importClass = "project"
	// importStdlib indicates a Go standard library dependency.
	importStdlib importClass = "stdlib"
	// importThirdParty indicates a third-party dependency.
	importThirdParty importClass = "third_party"
)

// classifyImportPath assigns an import path to a dependency class.
func classifyImportPath(path, modulePath string) importClass {
	path = strings.TrimSpace(path)
	if path == "" {
		return importThirdParty
	}
	if isStdlibImport(path) {
		return importStdlib
	}
	if modulePath != "" && hasPathPrefix(path, modulePath) {
		return importProject
	}
	return importThirdParty
}

// classifyImportPathWithModuleDeps assigns an import path to a dependency class while
// respecting nested-module boundaries recorded in the current module's dependency map.
func classifyImportPathWithModuleDeps(path, modulePath string, moduleDeps map[string]string) importClass {
	path = strings.TrimSpace(path)
	if path == "" {
		return importThirdParty
	}
	if isStdlibImport(path) {
		return importStdlib
	}
	if nestedModulePath, ok := longestModulePathMatch(path, moduleDeps); ok && nestedModulePath != "" && nestedModulePath != strings.TrimSpace(modulePath) {
		return importThirdParty
	}
	if modulePath != "" && hasPathPrefix(path, modulePath) {
		return importProject
	}
	return importThirdParty
}

// hasPathPrefix reports whether path is equal to prefix or has prefix as a path segment.
func hasPathPrefix(path, prefix string) bool {
	if path == prefix {
		return true
	}
	return strings.HasPrefix(path, prefix+"/")
}

// moduleVersionForImport finds the module version for a given import path.
func moduleVersionForImport(importPath string, versions map[string]string) (string, bool) {
	_, version, ok := longestModulePathMatchWithVersion(importPath, versions)
	if !ok {
		return "", false
	}
	return version, true
}

// longestModulePathMatch returns the longest module path prefix recorded for an import path.
func longestModulePathMatch(importPath string, versions map[string]string) (string, bool) {
	modulePath, _, ok := longestModulePathMatchWithVersion(importPath, versions)
	return modulePath, ok
}

// longestModulePathMatchWithVersion returns the longest matching module path prefix and version.
func longestModulePathMatchWithVersion(importPath string, versions map[string]string) (string, string, bool) {
	if importPath == "" || len(versions) == 0 {
		return "", "", false
	}
	longest := ""
	version := ""
	for modulePath, modVersion := range versions {
		if !hasPathPrefix(importPath, modulePath) {
			continue
		}
		if len(modulePath) > len(longest) {
			longest = modulePath
			version = modVersion
		}
	}
	if longest == "" {
		return "", "", false
	}
	return longest, version, true
}

// normalizeRelationMap converts relation sets into sorted slices per target.
func normalizeRelationMap(relations map[string]map[core.DependencyRelation]struct{}, deps map[string]struct{}) map[string][]core.DependencyRelation {
	if len(relations) == 0 && len(deps) == 0 {
		return nil
	}
	normalized := make(map[string][]core.DependencyRelation)
	for target, rels := range relations {
		normalized[target] = sortedRelations(rels)
	}
	for target := range deps {
		if _, ok := normalized[target]; !ok {
			normalized[target] = []core.DependencyRelation{core.RelationUsesType}
		}
	}
	return normalized
}

// sortedRelations converts a relation set to a sorted slice.
func sortedRelations(rels map[core.DependencyRelation]struct{}) []core.DependencyRelation {
	if len(rels) == 0 {
		return nil
	}
	values := make([]string, 0, len(rels))
	for rel := range rels {
		values = append(values, string(rel))
	}
	sort.Strings(values)
	relations := make([]core.DependencyRelation, 0, len(values))
	for _, rel := range values {
		relations = append(relations, core.DependencyRelation(rel))
	}
	return relations
}

// isStdlibImport reports whether an import path belongs to the standard library.
func isStdlibImport(path string) bool {
	if path == "C" {
		return true
	}
	root := strings.Split(path, "/")[0]
	return !strings.Contains(root, ".")
}

// sortedKeys returns a sorted slice of map keys.
func sortedKeys(values map[string]struct{}) []string {
	if len(values) == 0 {
		return nil
	}
	keys := make([]string, 0, len(values))
	for key := range values {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}

// sortedStringMapKeys returns a sorted slice of string-map keys.
func sortedStringMapKeys(values map[string]string) []string {
	if len(values) == 0 {
		return nil
	}
	keys := make([]string, 0, len(values))
	for key := range values {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}

// sortedMapKeys returns sorted keys for a map of string slices.
func sortedMapKeys(values map[string][]string) []string {
	keys := make([]string, 0, len(values))
	for key := range values {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}

// appendUnique appends a value if it's not already present.
func appendUnique(values []string, value string) []string {
	for _, existing := range values {
		if existing == value {
			return values
		}
	}
	return append(values, value)
}

// minInt returns the smaller of two ints.
func minInt(a, b int) int {
	if a < b {
		return a
	}
	return b
}
