// Package core holds language-agnostic domain types shared across services.
package core

import (
	"fmt"
	"path"
	"strings"
)

// SourceKind identifies the type of source container for ingested code.
type SourceKind string

const (
	// SourceKindGitRepo identifies a git-backed source repository.
	SourceKindGitRepo SourceKind = "git_repo"
	// SourceKindLocalDir identifies a local directory source.
	SourceKindLocalDir SourceKind = "local_dir"
)

// ArtifactKind identifies the distributable/importable unit represented by an ingest.
type ArtifactKind string

const (
	// ArtifactKindGoModule identifies a Go module artifact.
	ArtifactKindGoModule ArtifactKind = "go_module"
	// ArtifactKindPythonDistribution identifies a Python package distribution artifact.
	ArtifactKindPythonDistribution ArtifactKind = "python_distribution"
	// ArtifactKindNPMPackage identifies an npm package artifact.
	ArtifactKindNPMPackage ArtifactKind = "npm_package"
	// ArtifactKindRustCrate identifies a Rust crate artifact.
	ArtifactKindRustCrate ArtifactKind = "rust_crate"
)

// Language identifies the primary source language for a node or artifact.
type Language string

const (
	// LanguageGo identifies Go source.
	LanguageGo Language = "go"
	// LanguagePython identifies Python source.
	LanguagePython Language = "python"
	// LanguageJavaScript identifies JavaScript source.
	LanguageJavaScript Language = "javascript"
	// LanguageTypeScript identifies TypeScript source.
	LanguageTypeScript Language = "typescript"
	// LanguageRust identifies Rust source.
	LanguageRust Language = "rust"
)

// CodeUnitKind identifies the normalized kind of indexed code unit.
type CodeUnitKind string

const (
	// CodeUnitKindProject identifies a project/root code unit.
	CodeUnitKindProject CodeUnitKind = "project"
	// CodeUnitKindPackage identifies a package code unit.
	CodeUnitKindPackage CodeUnitKind = "package"
	// CodeUnitKindModule identifies a module code unit.
	CodeUnitKindModule CodeUnitKind = "module"
	// CodeUnitKindFile identifies a file/module-file code unit.
	CodeUnitKindFile CodeUnitKind = "file"
	// CodeUnitKindFunction identifies a function code unit.
	CodeUnitKindFunction CodeUnitKind = "function"
	// CodeUnitKindMethod identifies a method code unit.
	CodeUnitKindMethod CodeUnitKind = "method"
	// CodeUnitKindStruct identifies a struct code unit.
	CodeUnitKindStruct CodeUnitKind = "struct"
	// CodeUnitKindInterface identifies an interface code unit.
	CodeUnitKindInterface CodeUnitKind = "interface"
	// CodeUnitKindConstant identifies a constant code unit.
	CodeUnitKindConstant CodeUnitKind = "constant"
	// CodeUnitKindVariable identifies a variable code unit.
	CodeUnitKindVariable CodeUnitKind = "variable"
	// CodeUnitKindTypeAlias identifies a type alias code unit.
	CodeUnitKindTypeAlias CodeUnitKind = "type_alias"
	// CodeUnitKindGenericFunction identifies a generic function code unit.
	CodeUnitKindGenericFunction CodeUnitKind = "generic_function"
	// CodeUnitKindGenericType identifies a generic type code unit.
	CodeUnitKindGenericType CodeUnitKind = "generic_type"
	// CodeUnitKindInitializer identifies an init/initializer code unit.
	CodeUnitKindInitializer CodeUnitKind = "initializer"
)

// SourceRef is the stable handle for a source container branch across ingest operations.
type SourceRef struct {
	SourceID string
	Branch   string
}

// String returns the canonical source_ref representation.
func (r SourceRef) String() string {
	if r.SourceID == "" {
		return ""
	}
	if r.Branch == "" {
		return r.SourceID
	}
	return fmt.Sprintf("%s@%s", r.SourceID, r.Branch)
}

// ArtifactRef is the stable handle for an artifact branch across ingest operations.
type ArtifactRef struct {
	ArtifactID string
	Branch     string
}

// String returns the canonical artifact_ref representation.
func (r ArtifactRef) String() string {
	if r.ArtifactID == "" {
		return ""
	}
	if r.Branch == "" {
		return r.ArtifactID
	}
	return fmt.Sprintf("%s@%s", r.ArtifactID, r.Branch)
}

// TailSymbolForID derives the searchable tail symbol for one stable node ID.
func TailSymbolForID(id string) string {
	id = strings.TrimSpace(id)
	if id == "" {
		return ""
	}
	id = strings.TrimPrefix(id, "project:")
	id = strings.TrimSpace(strings.Trim(id, "/"))
	if id == "" {
		return ""
	}
	tail := strings.TrimSpace(path.Base(id))
	if tail == "" || tail == "." || tail == "/" {
		return id
	}
	return tail
}

// VersionInterval captures the closed interval for versioned nodes.
type VersionInterval struct {
	Start int64
	End   int64
}

// NodeMetadata carries versioning metadata for an existing node ID.
type NodeMetadata struct {
	ID                      string   // ID is the stable identifier for the node.
	IntroducedVersion       int64    // IntroducedVersion is the first semver ordinal where this ID appears.
	IntroducedCommit        string   // IntroducedCommit is the first commit where this ID appears.
	SnapshotStart           int64    // SnapshotStart is the first ingest snapshot where this node row is valid.
	SnapshotEnd             int64    // SnapshotEnd is the last ingest snapshot where this node row is valid.
	DefinitionVersionStart  int64    // DefinitionVersionStart is when the node's own code/content last changed in semver terms.
	DefinitionVersionEnd    int64    // DefinitionVersionEnd is when the node's own code/content stopped being current in semver terms.
	DefinitionSnapshotStart int64    // DefinitionSnapshotStart is when the node's own code/content last changed in snapshot terms.
	DefinitionSnapshotEnd   int64    // DefinitionSnapshotEnd is when the node's own code/content stopped being current in snapshot terms.
	DefinitionCommitStart   string   // DefinitionCommitStart is the commit where the node's own code/content last changed.
	DefinitionCommitEnd     string   // DefinitionCommitEnd is the commit where the node's own code/content stopped being current.
	LatestCommit            string   // LatestCommit is the most recent commit observed for this node UID.
	VersionSemverStr        string   // VersionSemverStr is the canonical semver string associated with this row's version start.
	VersionTimestamp        int64    // VersionTimestamp is the git commit UNIX timestamp associated with VersionStart.
	CommitTimestampEnd      int64    // CommitTimestampEnd closes one row's timestamp interval when the row stops being current.
	CommitMembership        []string // CommitMembership records the commits that still match this live row.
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

// CodeUnitKind returns the normalized code-unit taxonomy value for a block kind.
func (k BlockKind) CodeUnitKind() CodeUnitKind {
	switch k {
	case BlockKindFunc:
		return CodeUnitKindFunction
	case BlockKindMethod:
		return CodeUnitKindMethod
	case BlockKindStruct:
		return CodeUnitKindStruct
	case BlockKindInterface:
		return CodeUnitKindInterface
	case BlockKindConst:
		return CodeUnitKindConstant
	case BlockKindVar:
		return CodeUnitKindVariable
	case BlockKindTypeAlias:
		return CodeUnitKindTypeAlias
	case BlockKindGenericFunc:
		return CodeUnitKindGenericFunction
	case BlockKindGenericType:
		return CodeUnitKindGenericType
	case BlockKindInit:
		return CodeUnitKindInitializer
	default:
		return CodeUnitKindFile
	}
}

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
	ID                      string
	SourceID                string
	SourceKind              SourceKind
	ArtifactRef             ArtifactRef
	ArtifactKind            ArtifactKind
	Language                Language
	CodeUnitKind            CodeUnitKind
	Version                 VersionInterval // Version spans the semver lifetime of this node UID.
	Snapshot                VersionInterval // Snapshot spans the ingest-snapshot lifetime of this node UID.
	IntroducedVersion       int64           // IntroducedVersion is the first semver ordinal where this ID appeared.
	IntroducedCommit        string          // IntroducedCommit is the commit hash where this ID first appeared.
	DefinitionVersionStart  int64           // DefinitionVersionStart is when this node's own code/content last changed in semver terms.
	DefinitionVersionEnd    int64           // DefinitionVersionEnd is when this node's own code/content stopped being current in semver terms.
	DefinitionSnapshotStart int64           // DefinitionSnapshotStart is when this node's own code/content last changed in snapshot terms.
	DefinitionSnapshotEnd   int64           // DefinitionSnapshotEnd is when this node's own code/content stopped being current in snapshot terms.
	DefinitionCommitStart   string          // DefinitionCommitStart is the commit where this node's own code/content last changed.
	DefinitionCommitEnd     string          // DefinitionCommitEnd is the commit where this node's own code/content stopped being current.
	LatestCommit            string          // LatestCommit records the most recent commit observed for this node UID.
	VersionSemverStr        string          // VersionSemverStr is the canonical semver string associated with Version.Start.
	VersionTimestamp        int64           // VersionTimestamp is the git commit UNIX timestamp associated with Version.Start.
	CommitTimestampEnd      int64           // CommitTimestampEnd closes one row's commit-time interval when the row stops being current.
	CommitMembership        []string        // CommitMembership records the commits that still match this live row.
	RunID                   string
	ContainsIDs             []string // ContainsIDs lists stable child IDs owned by this project's contains edges.
	SummaryContextIDs       []string // SummaryContextIDs stores the merged, selected summary-context identifiers for this project.
	SummaryChildContextIDs  []string // SummaryChildContextIDs stores the selected direct child package IDs used as summary context.
	SummaryDepProjectIDs    []string // SummaryDepProjectIDs stores selected same-artifact dependency IDs used as summary context.
	SummaryDepPackageIDs    []string // SummaryDepPackageIDs stores selected package dependency IDs used as summary context.
	SummaryDepStdlibIDs     []string // SummaryDepStdlibIDs stores selected stdlib import paths used as summary context.
	SummaryDepThirdPartyIDs []string // SummaryDepThirdPartyIDs stores selected third-party import paths used as summary context.
	TailSymbol              string
	GoVersion               string
	Docstring               string // Docstring is the package-style comment for the project when available.
}

// Package carries structural data needed to persist a package node.
type Package struct {
	ID                      string
	ParentID                string
	SourceID                string
	SourceKind              SourceKind
	ArtifactRef             ArtifactRef
	ArtifactKind            ArtifactKind
	Language                Language
	CodeUnitKind            CodeUnitKind
	Version                 VersionInterval // Version spans the semver lifetime of this node UID.
	Snapshot                VersionInterval // Snapshot spans the ingest-snapshot lifetime of this node UID.
	IntroducedVersion       int64           // IntroducedVersion is the first semver ordinal where this ID appeared.
	IntroducedCommit        string          // IntroducedCommit is the commit hash where this ID first appeared.
	DefinitionVersionStart  int64           // DefinitionVersionStart is when this node's own code/content last changed in semver terms.
	DefinitionVersionEnd    int64           // DefinitionVersionEnd is when this node's own code/content stopped being current in semver terms.
	DefinitionSnapshotStart int64           // DefinitionSnapshotStart is when this node's own code/content last changed in snapshot terms.
	DefinitionSnapshotEnd   int64           // DefinitionSnapshotEnd is when this node's own code/content stopped being current in snapshot terms.
	DefinitionCommitStart   string          // DefinitionCommitStart is the commit where this node's own code/content last changed.
	DefinitionCommitEnd     string          // DefinitionCommitEnd is the commit where this node's own code/content stopped being current.
	LatestCommit            string          // LatestCommit records the most recent commit observed for this node UID.
	VersionSemverStr        string          // VersionSemverStr is the canonical semver string associated with Version.Start.
	VersionTimestamp        int64           // VersionTimestamp is the git commit UNIX timestamp associated with Version.Start.
	CommitTimestampEnd      int64           // CommitTimestampEnd closes one row's commit-time interval when the row stops being current.
	CommitMembership        []string        // CommitMembership records the commits that still match this live row.
	RunID                   string
	Build                   BuildLabels
	TailSymbol              string
	GoVersion               string
	Internal                bool
	IsTest                  bool
	ModulePath              string
	ContainsIDs             []string          // ContainsIDs lists stable child IDs owned by this package's contains edges.
	SummaryContextIDs       []string          // SummaryContextIDs stores the merged, selected summary-context identifiers for this package.
	SummaryChildContextIDs  []string          // SummaryChildContextIDs stores the selected direct child block IDs used as summary context.
	SummaryDepProjectIDs    []string          // SummaryDepProjectIDs stores selected same-artifact dependency IDs used as summary context.
	SummaryDepPackageIDs    []string          // SummaryDepPackageIDs stores selected package dependency IDs used as summary context.
	SummaryDepStdlibIDs     []string          // SummaryDepStdlibIDs stores selected stdlib import paths used as summary context.
	SummaryDepThirdPartyIDs []string          // SummaryDepThirdPartyIDs stores selected third-party import paths used as summary context.
	DepsPackage             []string          // DepsPackage lists direct package dependency IDs for logical traversal.
	DepsPackageVersions     map[string]string // DepsPackageVersions maps package dependency ID to module version.
	Docstring               string            // Docstring is the package comment for this package.
}

// Block carries structural data needed to persist a code block node.
type Block struct {
	ID                            string
	ParentID                      string
	SourceID                      string
	SourceKind                    SourceKind
	ArtifactRef                   ArtifactRef
	ArtifactKind                  ArtifactKind
	Language                      Language
	CodeUnitKind                  CodeUnitKind
	Version                       VersionInterval // Version spans the semver lifetime of this node UID.
	Snapshot                      VersionInterval // Snapshot spans the ingest-snapshot lifetime of this node UID.
	IntroducedVersion             int64           // IntroducedVersion is the first semver ordinal where this ID appeared.
	IntroducedCommit              string          // IntroducedCommit is the commit hash where this ID first appeared.
	DefinitionVersionStart        int64           // DefinitionVersionStart is when this node's own code/content last changed in semver terms.
	DefinitionVersionEnd          int64           // DefinitionVersionEnd is when this node's own code/content stopped being current in semver terms.
	DefinitionSnapshotStart       int64           // DefinitionSnapshotStart is when this node's own code/content last changed in snapshot terms.
	DefinitionSnapshotEnd         int64           // DefinitionSnapshotEnd is when this node's own code/content stopped being current in snapshot terms.
	DefinitionCommitStart         string          // DefinitionCommitStart is the commit where this node's own code/content last changed.
	DefinitionCommitEnd           string          // DefinitionCommitEnd is the commit where this node's own code/content stopped being current.
	LatestCommit                  string          // LatestCommit records the most recent commit observed for this node UID.
	VersionSemverStr              string          // VersionSemverStr is the canonical semver string associated with Version.Start.
	VersionTimestamp              int64           // VersionTimestamp is the git commit UNIX timestamp associated with Version.Start.
	CommitTimestampEnd            int64           // CommitTimestampEnd closes one row's commit-time interval when the row stops being current.
	CommitMembership              []string        // CommitMembership records the commits that still match this live row.
	RunID                         string
	TailSymbol                    string
	GoVersion                     string
	Kind                          BlockKind
	Visibility                    Visibility
	FilePath                      string
	ReceiverTypeID                string
	ContainsIDs                   []string                        // ContainsIDs lists stable child IDs owned by this block's contains edges.
	SummaryContextIDs             []string                        // SummaryContextIDs stores the merged, selected summary-context identifiers for this block work item.
	SummaryChildContextIDs        []string                        // SummaryChildContextIDs stores the selected child block IDs used as summary context.
	SummaryDepProjectIDs          []string                        // SummaryDepProjectIDs stores selected same-artifact dependency block IDs used as summary context.
	SummaryDepPackageIDs          []string                        // SummaryDepPackageIDs stores selected package dependency IDs used as summary context.
	SummaryDepStdlibIDs           []string                        // SummaryDepStdlibIDs stores selected stdlib import paths used as summary context.
	SummaryDepThirdPartyIDs       []string                        // SummaryDepThirdPartyIDs stores selected third-party import paths used as summary context.
	DependsOnIDs                  []string                        // DependsOnIDs lists stable block IDs owned by this block's structural depends_on edges.
	DefinesValueOfID              string                          // DefinesValueOfID stores the logical type target for const/var declarations.
	Internal                      bool                            // Internal reports whether the block lives under an internal package path.
	SCCID                         string                          // SCCID groups blocks in the same strongly connected component.
	SCCSize                       int                             // SCCSize reports the size of the strongly connected component.
	Level                         int                             // Level orders blocks by dependency depth within the impacted graph.
	DepsProject                   []string                        // DepsProject lists internal dependency IDs for search filters.
	DepsThirdParty                []string                        // DepsThirdParty lists third-party package imports for search filters.
	DepsStdlib                    []string                        // DepsStdlib lists standard library imports for search filters.
	DepsThirdPartyVersions        map[string]string               // DepsThirdPartyVersions maps import path to module version.
	DepsStdlibVersions            map[string]string               // DepsStdlibVersions maps stdlib import to Go version.
	DependencyRelationsProject    map[string][]DependencyRelation // DependencyRelationsProject maps internal IDs to relations.
	DependencyRelationsThirdParty map[string][]DependencyRelation // DependencyRelationsThirdParty maps import path to relations.
	DependencyRelationsStdlib     map[string][]DependencyRelation // DependencyRelationsStdlib maps stdlib import to relations.
	Build                         BuildLabels
	IsTest                        bool
	Content                       string            // Content is the source span for this block used in summarization.
	Docstring                     string            // Docstring is the parsed doc comment for this block.
	ExternalDocs                  map[string]string // ExternalDocs caches external docstrings keyed by dependency ID.
}

// ContainsEdge captures containment relationships for structural nodes.
type ContainsEdge struct {
	ParentID string
	ChildID  string
}

// DependencyEdge captures a block-level dependency relationship.
type DependencyEdge struct {
	FromID   string // FromID is the dependent block ID.
	ToID     string // ToID is the dependency block ID.
	Async    bool   // Async reports whether the dependency occurs in a go statement.
	Deferred bool   // Deferred reports whether the dependency occurs in a defer statement.
	Line     int    // Line is a representative call-site line (1-based).
	Column   int    // Column is a representative call-site column (1-based).
}

// DefinesValueEdge captures a const/var definition to its explicit type.
type DefinesValueEdge struct {
	FromID string // FromID is the const/var block ID.
	ToID   string // ToID is the type block ID.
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
	DefinesValueEdges   []DefinesValueEdge
	PackageDependencies []PackageDependencyEdge
}
