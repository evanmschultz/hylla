// Package core holds language-agnostic domain types shared across services.
package core

import "fmt"

// RepoRef is the stable handle for a repo branch across ingest operations.
type RepoRef struct {
	RepoID string
	Branch string
}

// String returns the canonical repo_ref representation.
func (r RepoRef) String() string {
	if r.RepoID == "" {
		return ""
	}
	if r.Branch == "" {
		return r.RepoID
	}
	return fmt.Sprintf("%s@%s", r.RepoID, r.Branch)
}

// VersionInterval captures the closed interval for versioned nodes.
type VersionInterval struct {
	Start int64
	End   int64
}

// BuildLabels capture build-constraint labels for filtering.
type BuildLabels struct {
	Goos   []string
	Goarch []string
	Tags   []string
}

// Visibility scopes API visibility for blocks.
type Visibility string

const (
	// VisibilityPublic marks exported/public API surfaces.
	VisibilityPublic Visibility = "public"
	// VisibilityPrivate marks unexported/private API surfaces.
	VisibilityPrivate Visibility = "private"
)

// BlockKind identifies the structural kind of a code block.
type BlockKind string

const (
	// BlockKindFunc represents a function declaration.
	BlockKindFunc BlockKind = "func"
	// BlockKindMethod represents a method declaration.
	BlockKindMethod BlockKind = "method"
	// BlockKindStruct represents a struct type declaration.
	BlockKindStruct BlockKind = "struct"
	// BlockKindInterface represents an interface type declaration.
	BlockKindInterface BlockKind = "interface"
	// BlockKindConst represents a const declaration.
	BlockKindConst BlockKind = "const"
	// BlockKindVar represents a var declaration.
	BlockKindVar BlockKind = "var"
	// BlockKindTypeAlias represents a type alias declaration.
	BlockKindTypeAlias BlockKind = "type_alias"
	// BlockKindGenericFunc represents a generic function declaration.
	BlockKindGenericFunc BlockKind = "generic_func"
	// BlockKindGenericType represents a generic type declaration.
	BlockKindGenericType BlockKind = "generic_type"
	// BlockKindInit represents an init function.
	BlockKindInit BlockKind = "init"
)

// DependencyRelation labels dependency edges for traversal and filtering.
type DependencyRelation string

const (
	// RelationCalls indicates a call-site dependency.
	RelationCalls DependencyRelation = "calls"
	// RelationUsesType indicates a type usage dependency.
	RelationUsesType DependencyRelation = "uses_type"
	// RelationImplements indicates a type implements relationship.
	RelationImplements DependencyRelation = "implements"
	// RelationEmbeds indicates a type embedding dependency.
	RelationEmbeds DependencyRelation = "embeds"
	// RelationReads indicates a read access dependency.
	RelationReads DependencyRelation = "reads"
	// RelationWrites indicates a write access dependency.
	RelationWrites DependencyRelation = "writes"
	// RelationConverts indicates a conversion dependency.
	RelationConverts DependencyRelation = "converts"
	// RelationAsserts indicates a type assertion dependency.
	RelationAsserts DependencyRelation = "asserts"
	// RelationPanics indicates a panic-causing dependency.
	RelationPanics DependencyRelation = "panics"
)

// Project carries structural data needed to persist a project node.
type Project struct {
	ID        string
	RepoRef   RepoRef
	Version   VersionInterval
	RunID     string
	GoVersion string
}

// Package carries structural data needed to persist a package node.
type Package struct {
	ID         string
	ParentID   string
	RepoRef    RepoRef
	Version    VersionInterval
	RunID      string
	Build      BuildLabels
	Internal   bool
	IsTest     bool
	ModulePath string
}

// Block carries structural data needed to persist a code block node.
type Block struct {
	ID             string
	ParentID       string
	RepoRef        RepoRef
	Version        VersionInterval
	RunID          string
	Kind           BlockKind
	Visibility     Visibility
	FilePath       string
	ReceiverTypeID string
	Internal       bool     // Internal reports whether the block lives under an internal package path.
	SCCID          string   // SCCID groups blocks in the same strongly connected component.
	SCCSize        int      // SCCSize reports the size of the strongly connected component.
	Level          int      // Level orders blocks by dependency depth within the impacted graph.
	DepsProject    []string // DepsProject lists internal dependency IDs for search filters.
	DepsThirdParty []string // DepsThirdParty lists third-party package imports for search filters.
	DepsStdlib     []string // DepsStdlib lists standard library imports for search filters.
	Build          BuildLabels
	IsTest         bool
}

// ContainsEdge captures containment relationships for structural nodes.
type ContainsEdge struct {
	ParentID string
	ChildID  string
}

// DependencyEdge captures a block-level dependency relationship.
type DependencyEdge struct {
	FromID        string
	ToID          string
	Relation      DependencyRelation
	Async         bool
	Deferred      bool
	Line          int
	Column        int
	ModuleVersion string
}

// PackageDependencyEdge captures a package import relationship.
type PackageDependencyEdge struct {
	FromID        string
	ToID          string
	ModuleVersion string
}

// StructuralBatch groups structural data for a single write pass.
type StructuralBatch struct {
	Projects            []Project
	Packages            []Package
	Blocks              []Block
	ContainsEdges       []ContainsEdge
	BlockDependencies   []DependencyEdge
	PackageDependencies []PackageDependencyEdge
}
