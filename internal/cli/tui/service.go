// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"encoding/json"
	"fmt"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// Service bridges the TUI to the CLI runtime.
type Service interface {
	// Config returns the resolved configuration.
	Config() core.Config
	// GraphList returns selectable graph targets for explorer and setup flows.
	GraphList(ctx context.Context) ([]GraphOption, error)
	// ListDgraphContainers returns status for running Dgraph containers.
	ListDgraphContainers(ctx context.Context) ([]DgraphContainer, error)
	// StartDgraph launches a Dgraph Docker container.
	StartDgraph(ctx context.Context, opts DgraphStartOptions) error
	// DgraphDefaults returns the default Dgraph Docker settings.
	DgraphDefaults() DgraphStartOptions
	// DgraphGraphOptions returns selectable Dgraph graph targets.
	DgraphGraphOptions(ctx context.Context) ([]GraphOption, error)
	// MCPGraphOptions returns selectable MCP graph targets.
	MCPGraphOptions(ctx context.Context) ([]GraphOption, error)
	// StartMCP launches an MCP server and returns instance metadata.
	StartMCP(ctx context.Context, opts MCPOptions) (*MCPInstance, error)
	// StopMCP stops a running MCP server instance.
	StopMCP(ctx context.Context, id string) error
	// DismissMCP removes a terminal MCP server instance from the process list.
	DismissMCP(ctx context.Context, id string) error
	// MCPInstances returns the current MCP server instances.
	MCPInstances() []MCPInstance
	// MCPChatCompletion runs graph chat through one or more running MCP servers.
	MCPChatCompletion(ctx context.Context, req MCPChatRequest) (string, error)
	// InspectInstances returns the current ingest instances.
	InspectInstances() []InspectInstance
	// StartInspect launches an ingest run and returns a running instance.
	StartInspect(ctx context.Context, plan InspectPlan) (*InspectInstance, error)
	// StartInspectBatch launches one parent ingest process plus one child ingest per selected module version.
	StartInspectBatch(ctx context.Context, plan InspectPlan) (*InspectInstance, error)
	// StopInspect stops a running ingest instance.
	StopInspect(ctx context.Context, id string) error
	// DismissInspect removes a terminal ingest instance from the process list.
	DismissInspect(ctx context.Context, id string) error
	// ResolveSourceVersion loads branch-scoped version metadata for either a local Git source or a GitHub source URL.
	ResolveSourceVersion(ctx context.Context, plan InspectPlan) (RepoVersionOptions, error)
	// ResolveSourceCommits loads branch-scoped commit picker options for either a local Git source or a GitHub source URL.
	ResolveSourceCommits(ctx context.Context, plan InspectPlan, limit int) ([]RepoCommitOption, error)
	// ResolveRepoVersion loads branch-scoped version metadata for a GitHub source URL.
	ResolveRepoVersion(ctx context.Context, repoURL string, runID string, branch string) (RepoVersionOptions, error)
	// ResolveRepoCommits loads branch-scoped commit picker options for a GitHub source URL.
	ResolveRepoCommits(ctx context.Context, repoURL string, runID string, branch string, limit int) ([]RepoCommitOption, error)
	// ArtifactList returns typed artifact rows for the explorer surface.
	ArtifactList(ctx context.Context, req ArtifactListRequest) (ArtifactListResponse, error)
	// ArtifactOverview returns one typed artifact overview payload for inspector rendering.
	ArtifactOverview(ctx context.Context, req ArtifactOverviewRequest) (ArtifactOverviewResponse, error)
	// NodeFull returns one typed node expansion payload for inspector rendering.
	NodeFull(ctx context.Context, req NodeFullRequest) (NodeFullResponse, error)
	// RefsFind returns one typed references payload for explorer drill-down.
	RefsFind(ctx context.Context, req RefsFindRequest) (RefsFindResponse, error)
	// GraphNav returns one typed graph traversal payload for explorer drill-down.
	GraphNav(ctx context.Context, req GraphNavRequest) (GraphNavResponse, error)
	// SearchGraph runs a phrase-first graph search across the selected scope.
	SearchGraph(ctx context.Context, req SearchRequest) (SearchResponse, error)
	// RepoDeleteOptions returns selectable artifacts for the TUI delete flow.
	RepoDeleteOptions(ctx context.Context) ([]RepoDeleteOption, error)
	// RepoDeletePreview returns branch/index details for one artifact delete confirmation step.
	RepoDeletePreview(ctx context.Context, repoID string) (RepoDeletePreview, error)
	// DeleteRepoBranch removes one ingested branch lineage for an artifact.
	DeleteRepoBranch(ctx context.Context, repoID string, branch string) error
	// DeleteRepo removes all ingested data for one artifact across every branch lineage.
	DeleteRepo(ctx context.Context, repoID string) error
	// UpdateArtifactOptions returns selectable ingested repo/branch update targets for the TUI update flow.
	UpdateArtifactOptions(ctx context.Context) ([]UpdateArtifactOption, error)
	// StartUpdateArtifacts launches one background update run and returns the running instance.
	StartUpdateArtifacts(ctx context.Context, req UpdateArtifactsRequest) (*InspectInstance, error)
	// UpdateArtifacts executes one batch update for the selected repo/branch targets.
	UpdateArtifacts(ctx context.Context, req UpdateArtifactsRequest) error
	// SetUpdatePolicy persists one explicit update policy selection for an ingested lineage.
	SetUpdatePolicy(ctx context.Context, req UpdatePolicyRequest) error
	// LLMConfigReport returns the resolved LLM config report.
	LLMConfigReport(ctx context.Context) (string, error)
	// SearchContext runs a keyword search for chat context.
	SearchContext(ctx context.Context, req SearchRequest) ([]SearchResult, error)
	// ChatCompletion runs a chat completion with the configured provider.
	ChatCompletion(ctx context.Context, req ChatRequest) (string, error)
	// EnvPath returns the path to the Hylla env file.
	EnvPath() (string, error)
	// ReadEnvFile reads the current env file entries.
	ReadEnvFile() (map[string]string, error)
	// UpsertEnvEntry writes an env var to the env file.
	UpsertEnvEntry(key, value string) error
	// SaveTUISettings persists TUI settings into config.toml.
	SaveTUISettings(ctx context.Context, patch TUISettingsPatch) error
}

// GraphScope identifies the graph and artifact selection for explorer queries.
type GraphScope struct {
	// GraphRefs scopes the request to one or more graph registry keys.
	GraphRefs []string
	// ArtifactRef pins the request to one artifact when needed.
	ArtifactRef string
	// Branch overrides the selected artifact branch when provided.
	Branch string
}

// LogBuffer exposes log content for viewports.
type LogBuffer interface {
	String() string
	ConsumeChanged() bool
}

// GraphOption describes a selectable graph target.
type GraphOption struct {
	Name    string
	Label   string
	Backend string
	Addr    string
}

// DgraphContainer summarizes a Docker container status.
type DgraphContainer struct {
	Name   string
	Status string
	Ports  string
}

// DgraphStartOptions capture Docker startup overrides.
type DgraphStartOptions struct {
	Name     string
	GRPCPort int
	HTTPPort int
	Image    string
	Volume   string
}

// MCPOptions configure MCP server startup.
type MCPOptions struct {
	ListenAddr string
	Endpoint   string
	GraphRefs  []string
	// StartDgraph requests launching Dgraph before MCP.
	StartDgraph bool
	Dgraph      DgraphStartOptions
}

// MCPInstance describes a running MCP server.
type MCPInstance struct {
	ID         string
	ListenAddr string
	Endpoint   string
	GraphRefs  []string
	StartedAt  time.Time
	Status     string
	// LogFilePath points at the persisted log file for this MCP process when available.
	LogFilePath string
	Logs        LogBuffer
}

// MCPChatRequest captures a graph chat request routed through MCP tool calls.
type MCPChatRequest struct {
	// SessionID identifies the originating chat session for UI/log correlation.
	SessionID   string
	InstanceIDs []string
	Query       string
	Prompt      string
	ProviderRef string
	Model       string
	MaxTokens   int
	Temperature float64
	Timeout     time.Duration
	// Stream receives text deltas from the user-facing final LLM answer.
	Stream func(string)
	// Progress receives planner/tool-loop updates during graph chat execution.
	Progress func(MCPChatProgress)
}

// MCPChatProgress captures one progress update emitted by the graph chat tool loop.
type MCPChatProgress struct {
	Step       int
	StepMax    int
	Stage      string
	InstanceID string
	ToolName   string
	Detail     string
}

// InspectPlan captures an ingest request from the TUI.
type InspectPlan struct {
	SourceDir      string
	SourceURL      string
	Branch         string
	GraphRef       string
	EnrichmentMode string
	// BatchVersions carries selected version tags for multi-module batch ingest.
	BatchVersions []string
	// DgraphAddr overrides the Dgraph address.
	DgraphAddr string
	// Ref overrides the Git ref selection.
	Ref string
	// Version overrides the semver selection.
	Version string
	// RunID overrides the inspect run ID.
	RunID string
	// Advanced contains optional overrides.
	Advanced InspectAdvanced
	// AdvancedSet reports whether advanced overrides were configured.
	AdvancedSet bool
}

// InspectAdvanced captures advanced inspect overrides.
type InspectAdvanced struct {
	ArtifactID      string
	Branch          string
	Commit          string
	Ref             string
	Version         string
	RunID           string
	SummaryProvider string
	SummaryModel    string
	EmbeddingModel  string
}

// InspectInstance describes a running ingest job.
type InspectInstance struct {
	ID        string
	Title     string
	StartedAt time.Time
	Status    string
	// State reports the normalized ingest lifecycle state without progress suffixes.
	State string
	// ArtifactRef records the lineage targeted by the ingest/update run when available.
	ArtifactRef string
	// Progress is the current runtime completed count when available.
	Progress int
	// Total is the current runtime total count when available.
	Total int
	// ProgressMessage is the latest runtime status message without raw count duplication when available.
	ProgressMessage string
	// UpdatedAt reports when the runtime progress last changed.
	UpdatedAt time.Time
	// LogFilePath points at the persisted log file for this ingest process when available.
	LogFilePath string
	Logs        LogBuffer
	Done        <-chan error
}

// RepoVersionOptions capture version metadata for GitHub source ingest prompts.
type RepoVersionOptions struct {
	// GitRepo reports whether the selected source can surface Git branch/tag/commit selection.
	GitRepo               bool
	RunID                 string
	LatestRelease         string
	LatestTag             string
	LatestSemver          string
	CurrentPackageVersion string
	BranchHeadRelation    RepoVersionHeadRelation
	BranchHeadAhead       int
	BranchHeadBehind      int
	DefaultBranch         string
	Versioned             bool
	BranchOptions         []RepoBranchOption
	VersionOptions        []RepoVersionOption
	// ModuleLatestOptions groups the latest semver tag per module prefix for batch selection.
	ModuleLatestOptions []RepoModuleLatestOption
	CommitOptions       []RepoCommitOption
}

// RepoVersionHeadRelation captures how the selected branch head compares to the current package version.
type RepoVersionHeadRelation string

const (
	// RepoVersionHeadRelationUnknown reports that the comparison could not be determined.
	RepoVersionHeadRelationUnknown RepoVersionHeadRelation = "unknown"
	// RepoVersionHeadRelationSame reports that branch head equals the current package version commit.
	RepoVersionHeadRelationSame RepoVersionHeadRelation = "same"
	// RepoVersionHeadRelationAhead reports that branch head is ahead of the current package version.
	RepoVersionHeadRelationAhead RepoVersionHeadRelation = "ahead"
	// RepoVersionHeadRelationBehind reports that branch head is behind the current package version.
	RepoVersionHeadRelationBehind RepoVersionHeadRelation = "behind"
	// RepoVersionHeadRelationDiverged reports that branch head and current package version diverged.
	RepoVersionHeadRelationDiverged RepoVersionHeadRelation = "diverged"
)

// RepoBranchOption captures one branch picker row.
type RepoBranchOption struct {
	Name    string
	Display string
}

// RepoVersionOption captures one version picker row.
type RepoVersionOption struct {
	Version     string
	Hash        string
	Description string
	Display     string
}

// RepoModuleLatestOption captures the latest semver tag for one module prefix.
type RepoModuleLatestOption struct {
	// Module is the semver tag prefix. The empty string represents the source root artifact.
	Module string
	// Version is the selected latest semver tag for the module.
	Version string
	// Hash is the short commit hash for the tagged commit.
	Hash string
	// Description is the tagged commit subject line.
	Description string
	// Display is the rendered picker label.
	Display string
}

// RepoCommitOption captures one commit picker row.
type RepoCommitOption struct {
	Hash    string
	Display string
}

// ArtifactListRequest captures a graph artifact listing request.
type ArtifactListRequest struct {
	// GraphRefs scopes the request to one or more graph registry keys.
	GraphRefs []string
	// Limit caps the number of returned artifacts.
	Limit int
}

// ArtifactListItem captures one artifact row returned by the explorer surface.
type ArtifactListItem struct {
	// GraphRef identifies the graph that produced this row.
	GraphRef string
	// ArtifactRef is the artifact-level identifier.
	ArtifactRef string
	// Branch is the git branch for this row.
	Branch string
	// CurrentSnapshot is the activated snapshot number.
	CurrentSnapshot int64
	// IngestSnapshot is the latest structural snapshot.
	IngestSnapshot int64
	// LatestTag is the latest reachable git tag.
	LatestTag string
	// LatestRelease is the latest GitHub release tag.
	LatestRelease string
	// EnrichmentMode reports structural_only|embeddings_only|full_enrichment.
	EnrichmentMode string
	// EnrichmentStatus reports the latest enrichment lifecycle state.
	EnrichmentStatus string
	// SummaryAvailable reports whether summaries are available.
	SummaryAvailable bool
	// ProcessedAt is the latest ingest timestamp.
	ProcessedAt string
	// Source identifies the query source backing this row.
	Source string
}

// ArtifactListResponse captures the merged artifact list and raw payloads.
type ArtifactListResponse struct {
	// GraphRefs records the graph scope used to gather artifact rows.
	GraphRefs []string
	// Source records the backing query source when it is uniform.
	Source string
	// Count records the number of returned artifact rows.
	Count int
	// Artifacts contains the merged artifact rows.
	Artifacts []ArtifactListItem
	// Responses carries raw payloads keyed by graph for debug inspection.
	Responses map[string]json.RawMessage
}

// ArtifactOverviewRequest captures one artifact overview query.
type ArtifactOverviewRequest struct {
	// Scope identifies the graph and artifact selection for the overview query.
	Scope GraphScope
	// Limit caps the example rows returned by the overview query.
	Limit int
	// IncludeSummary requests summary fields when available.
	IncludeSummary bool
	// Snapshot pins the overview to one historical ingest snapshot when non-zero.
	Snapshot int64
}

// ArtifactOverviewResponse captures one raw overview payload.
type ArtifactOverviewResponse struct {
	// GraphRef identifies the graph that produced this payload.
	GraphRef string
	// ArtifactRef records the artifact queried for this payload.
	ArtifactRef string
	// Branch records the selected artifact branch when present.
	Branch string
	// Limit records the requested example cap.
	Limit int
	// IncludeSummary records whether summaries were requested.
	IncludeSummary bool
	// Snapshot records the pinned snapshot used for this payload when non-zero.
	Snapshot int64
	// Response carries the raw overview payload.
	Response json.RawMessage
}

// NodeFullRequest captures one node expansion query.
type NodeFullRequest struct {
	// Scope identifies the graph and artifact selection for the expansion query.
	Scope GraphScope
	// NodeID is the stable node identifier.
	NodeID string
	// DetailMode controls raw vs normal node detail payloads.
	DetailMode string
	// TraversalScope controls reverse-edge expansion scope.
	TraversalScope string
	// Limit caps reverse-edge expansion.
	Limit int
	// Snapshot pins expansion to one historical ingest snapshot when non-zero.
	Snapshot int64
}

// NodeFullResponse captures one raw node expansion payload.
type NodeFullResponse struct {
	// GraphRef identifies the graph that produced this payload.
	GraphRef string
	// ArtifactRef records the artifact queried for this payload.
	ArtifactRef string
	// Branch records the selected artifact branch when present.
	Branch string
	// NodeID is the stable node identifier.
	NodeID string
	// DetailMode records whether the payload was requested in raw or normal mode.
	DetailMode string
	// TraversalScope records the traversal scope used for expansion.
	TraversalScope string
	// Limit records the reverse-edge cap.
	Limit int
	// Snapshot records the pinned snapshot used for this payload when non-zero.
	Snapshot int64
	// Response carries the raw expansion payload.
	Response json.RawMessage
}

// ReferenceItem captures one flattened refs.find result row.
type ReferenceItem struct {
	// ID is the stable node identifier.
	ID string
	// ArtifactRef is the artifact-level identifier.
	ArtifactRef string
	// Branch is the git branch for this row.
	Branch string
	// SourceID is the upstream source node identifier.
	SourceID string
	// ParentID is the parent node identifier when available.
	ParentID string
	// FilePath is the source file path when available.
	FilePath string
	// BlockKind identifies the code block kind when available.
	BlockKind string
}

// ReferencesDedupe summarizes flattened refs.find counts.
type ReferencesDedupe struct {
	// Total counts all traversed source refs.
	Total int
	// Unique counts unique flattened refs.
	Unique int
	// Duplicates counts source refs removed by dedupe.
	Duplicates int
}

// ReferencesRoot captures the root node returned by refs.find.
type ReferencesRoot struct {
	// ID is the stable node identifier.
	ID string
	// ArtifactRef is the artifact-level identifier.
	ArtifactRef string
	// Branch is the git branch for this row.
	Branch string
	// SourceID is the upstream source node identifier.
	SourceID string
	// ParentID is the parent node identifier when available.
	ParentID string
	// FilePath is the source file path when available.
	FilePath string
	// BlockKind identifies the code block kind when available.
	BlockKind string
}

// RefsFindRequest captures one reference traversal query.
type RefsFindRequest struct {
	// Scope identifies the graph and artifact selection for the traversal.
	Scope GraphScope
	// NodeID is the stable node identifier.
	NodeID string
	// NodeType selects block or package edges.
	NodeType string
	// Direction selects inbound or outbound edges.
	Direction string
	// TraversalScope selects artifact, source, or global edge expansion.
	TraversalScope string
	// Limit caps returned references.
	Limit int
	// Snapshot pins the traversal to one historical ingest snapshot when non-zero.
	Snapshot int64
}

// RefsFindResponse captures one flattened references payload.
type RefsFindResponse struct {
	// GraphRef identifies the graph that produced this payload.
	GraphRef string
	// ArtifactRef records the artifact queried for this payload.
	ArtifactRef string
	// Branch records the selected artifact branch when present.
	Branch string
	// NodeID is the stable node identifier.
	NodeID string
	// Root captures the root node returned by the traversal.
	Root *ReferencesRoot
	// Results contains flattened reference rows.
	Results []ReferenceItem
	// Dedupe summarizes the dedupe counts.
	Dedupe ReferencesDedupe
	// Snapshot records the pinned snapshot used for this payload when non-zero.
	Snapshot int64
	// Response carries the raw traversal payload.
	Response json.RawMessage
}

// GraphNavRequest captures one graph navigation query.
type GraphNavRequest struct {
	// Scope identifies the graph and artifact selection for the traversal.
	Scope GraphScope
	// NodeID is the stable node identifier.
	NodeID string
	// Edge selects the predicate to traverse.
	Edge string
	// Direction selects inbound or outbound traversal.
	Direction string
	// TraversalScope selects artifact, source, or global edge expansion.
	TraversalScope string
	// Depth caps recursion depth.
	Depth int
	// Limit caps returned root nodes.
	Limit int
	// Snapshot pins the traversal to one historical ingest snapshot when non-zero.
	Snapshot int64
}

// GraphNavItem captures one flattened graph navigation row.
type GraphNavItem struct {
	// ID is the stable node identifier.
	ID string
	// ArtifactRef is the artifact-level identifier.
	ArtifactRef string
	// Branch is the git branch for this row.
	Branch string
	// ParentID is the parent node identifier when available.
	ParentID string
	// FilePath is the source file path when available.
	FilePath string
	// BlockKind identifies the code block kind when available.
	BlockKind string
	// TailSymbol stores the searchable tail symbol when available.
	TailSymbol string
	// Visibility records the identifier visibility when available.
	Visibility string
	// Internal reports whether the row lives under an internal package path.
	Internal bool
	// IsTest reports whether the row represents a test node.
	IsTest bool
}

// GraphNavDedupe summarizes flattened graph navigation counts.
type GraphNavDedupe struct {
	// Total counts all traversed nodes.
	Total int
	// Unique counts unique flattened nodes.
	Unique int
	// Duplicates counts traversed nodes removed by dedupe.
	Duplicates int
}

// GraphNavResponse captures one flattened graph navigation payload.
type GraphNavResponse struct {
	// GraphRef identifies the graph that produced this payload.
	GraphRef string
	// ArtifactRef records the artifact queried for this payload.
	ArtifactRef string
	// Branch records the selected artifact branch when present.
	Branch string
	// NodeID is the stable node identifier.
	NodeID string
	// Edge records the traversed edge.
	Edge string
	// Direction records the traversal direction.
	Direction string
	// TraversalScope records the traversal scope used for expansion.
	TraversalScope string
	// Depth records the recursion depth.
	Depth int
	// Limit records the root-node cap.
	Limit int
	// Results contains flattened navigation rows.
	Results []GraphNavItem
	// Dedupe summarizes the dedupe counts.
	Dedupe GraphNavDedupe
	// Snapshot records the pinned snapshot used for this payload when non-zero.
	Snapshot int64
	// Response carries the raw traversal payload.
	Response json.RawMessage
}

// KnownGitHubRepoOption captures one known GitHub source input suggestion.
type KnownGitHubRepoOption struct {
	Input   string // Input is the source value populated when the picker row is selected.
	Display string // Display is the rendered suggestion label.
}

// UpdatePolicyRequest captures one TUI policy adoption or edit request.
type UpdatePolicyRequest struct {
	// ArtifactRef identifies the stored lineage whose policy should change.
	ArtifactRef string
	// Mode selects stable_release|floating_branch|pinned.
	Mode string
}

// UpdateArtifactOption captures one selectable repo/branch update target for the TUI update picker.
type UpdateArtifactOption struct {
	// TargetID identifies the grouped repo/branch target row.
	TargetID string
	// Display is the rendered picker label.
	Display string
	// Branch records the branch stored on the lineage when one is available.
	Branch string
	// Mode reports the effective update mode rendered in the picker.
	Mode string
	// ActionClass reports the resolved work class for the grouped target.
	ActionClass string
	// Reason explains why the target is or is not actionable.
	Reason string
	// RequestedRef records the next ref the update flow would request when the target has one shared ref.
	RequestedRef string
	// TargetCommit records the commit hash that the update flow would target when the target has one shared commit.
	TargetCommit string
	// Selectable reports whether the row can be entered or selected.
	Selectable bool
	// LineageCount records how many stored lineages belong to the grouped target.
	LineageCount int
	// ActionableCount records how many lineages would execute if this target is selected.
	ActionableCount int
	// ArtifactRefs records the concrete lineage refs that would execute if this target is selected.
	ArtifactRefs []string
	// LineageRefs records every stored lineage ref grouped under this target.
	LineageRefs []string
	// PolicyArtifactRef identifies the single lineage whose policy should be edited in-screen when available.
	PolicyArtifactRef string
	// PolicyMode records the effective mode for the editable lineage when PolicyArtifactRef is set.
	PolicyMode string
	// SourceChoiceRequired reports whether this grouped target needs an explicit local-vs-remote decision before it can execute.
	SourceChoiceRequired bool
	// SourceChoice records the accepted local-vs-remote decision when one was already chosen.
	SourceChoice string
	// SourceRelation reports how the local checkout compares to the tracked remote target when a matching checkout was found.
	SourceRelation string
	// LocalSourceDir records the matching local checkout used for source-choice evaluation when available.
	LocalSourceDir string
	// LocalCommit records the local checkout HEAD commit used for comparison when available.
	LocalCommit string
	// RemoteCommit records the tracked remote target commit used for comparison when available.
	RemoteCommit string
	// LocalAhead reports how many commits local HEAD is ahead when applicable.
	LocalAhead int
	// RemoteAhead reports how many commits the tracked remote target is ahead when applicable.
	RemoteAhead int
}

// UpdateArtifactsRequest captures one batch update request from the TUI.
type UpdateArtifactsRequest struct {
	// TargetIDs identifies the selected repo/branch targets to update.
	TargetIDs []string
	// SourceChoices records explicit local-vs-remote selections keyed by grouped target id.
	SourceChoices map[string]string
}

// RepoDeleteOption captures one artifact row for the TUI delete picker.
type RepoDeleteOption struct {
	ArtifactID    string
	Display       string
	BranchCount   int
	DefaultBranch string
}

// RepoDeletePreview captures artifact details shown before destructive deletion.
type RepoDeletePreview struct {
	ArtifactID    string
	DefaultBranch string
	Branches      []RepoDeleteBranch
	HasRepoIndex  bool
	// LegacyUnscopedCount reports how many empty-branch legacy lineages exist for whole-artifact cleanup only.
	LegacyUnscopedCount int
}

// RepoDeleteBranch captures one branch lineage affected by artifact deletion.
type RepoDeleteBranch struct {
	// Name is the stored branch value. The empty string represents a legacy unscoped lineage.
	Name string
	// Display is the UI-facing branch label.
	Display             string
	CurrentSnapshot     int64
	LastProcessedCommit string
	// LegacyUnscoped reports whether this row represents an empty branch legacy lineage.
	LegacyUnscoped bool
}

// RepoDeleteAuditCheck captures one audit bucket and its remaining node count.
type RepoDeleteAuditCheck struct {
	Label string
	Count int
}

// RepoDeleteAuditReport captures post-delete audit results for one artifact or branch lineage.
type RepoDeleteAuditReport struct {
	ArtifactID     string
	Branch         string
	ScopeLabel     string
	RemainingCount int
	AffectedChecks []RepoDeleteAuditCheck
}

// Clean reports whether the audit found any remaining artifact-owned nodes.
func (r RepoDeleteAuditReport) Clean() bool {
	return r.RemainingCount == 0
}

// SummaryLines renders the audit report into user-facing modal lines.
func (r RepoDeleteAuditReport) SummaryLines() []string {
	lines := []string{
		"Deletion completed, but the cleanup audit found remaining artifact-owned nodes.",
		fmt.Sprintf("Target: %s", r.ScopeLabel),
		fmt.Sprintf("Remaining nodes: %d", r.RemainingCount),
	}
	for _, check := range r.AffectedChecks {
		if check.Count <= 0 {
			continue
		}
		lines = append(lines, fmt.Sprintf("%s: %d", check.Label, check.Count))
	}
	return lines
}

// RepoDeleteAuditError reports that a delete operation finished but the cleanup audit found leftovers.
type RepoDeleteAuditError struct {
	Report RepoDeleteAuditReport
}

// Error formats a concise audit failure summary.
func (e *RepoDeleteAuditError) Error() string {
	if e == nil {
		return ""
	}
	if e.Report.ScopeLabel != "" {
		return fmt.Sprintf("delete audit failed for %s: %d remaining artifact-owned nodes", e.Report.ScopeLabel, e.Report.RemainingCount)
	}
	return fmt.Sprintf("delete audit failed: %d remaining artifact-owned nodes", e.Report.RemainingCount)
}

// SearchRequest captures graph exploration search requests.
type SearchRequest struct {
	// GraphRefs scopes the request to one or more graph registry keys.
	GraphRefs []string
	// ArtifactRef pins keyword/vector search to one artifact when needed.
	ArtifactRef string
	// Branch overrides the selected artifact branch when provided.
	Branch string
	// Snapshot pins the search to one historical ingest snapshot when non-zero.
	Snapshot int64
	// Query is the user-entered search phrase.
	Query string
	// VisibilityMode controls whether private results are included.
	VisibilityMode string
	// TestMode controls whether test results are included.
	TestMode string
	// InternalMode controls whether internal-package results are included.
	InternalMode string
	// IDSearchMode controls tail-symbol vs exact full-id matching.
	IDSearchMode string
	// Fields selects keyword predicates to search.
	Fields []string
	// Field selects the embedding predicate for vector search.
	Field string
	// Vector is the raw embedding vector when vector search is driven directly.
	Vector []float32
	// QueryText is optional text to embed when vector search is selected.
	QueryText string
	// EmbeddingModel overrides the default embedding model when provided.
	EmbeddingModel string
	// NodeType scopes the search to blocks, packages, projects, or any.
	NodeType string
	// Limit caps the number of returned nodes per source.
	Limit int
	// SearchTypes selects keyword, vector, or hybrid search.
	SearchTypes []string
}

// SearchResultMetadata summarizes ranking and source merge details for a search hit.
type SearchResultMetadata struct {
	// Sources counts hits contributed by each source type.
	Sources map[string]int
	// Ranks stores the best rank seen for each source type.
	Ranks map[string]int
	// Score aggregates the merged ranking score for the hit.
	Score int
	// TotalHits stores the total number of merged source hits.
	TotalHits int
}

// SearchResult captures a single search result.
type SearchResult struct {
	// GraphRef identifies the graph that produced this result.
	GraphRef string
	// ID is the stable node identifier.
	ID string
	// NodeType identifies the node kind returned by search.
	NodeType string
	// ArtifactRef is the artifact-level identifier.
	ArtifactRef string
	// Branch is the git branch for this row.
	Branch string
	// ParentID is the parent node identifier when available.
	ParentID string
	// FilePath is the source file path when available.
	FilePath string
	// BlockKind identifies the code block kind when available.
	BlockKind string
	// TailSymbol stores the searchable tail symbol when available.
	TailSymbol string
	// Visibility records the identifier visibility when available.
	Visibility string
	// Internal reports whether the row lives under an internal package path.
	Internal bool
	// IsTest reports whether the row represents a test node.
	IsTest bool
	// Summary is the rendered summary text when available.
	Summary string
	// Docstring is the rendered docstring text when available.
	Docstring string
	// Metadata summarizes search merge and ranking details.
	Metadata SearchResultMetadata
}

// SearchResponseMeta summarizes the request and merge details for one search response.
type SearchResponseMeta struct {
	// GraphRefs scopes the response to one or more graph registry keys.
	GraphRefs []string
	// Sources records the active search source types.
	Sources []string
	// Limit records the per-source result cap.
	Limit int
	// NodeType records the selected node type filter.
	NodeType string
	// VisibilityMode records the visibility search mode used for this query.
	VisibilityMode string
	// TestMode records the test filtering mode used for this query.
	TestMode string
	// InternalMode records the internal-package filtering mode used for this query.
	InternalMode string
	// IDSearchMode records the ID search mode used for this query.
	IDSearchMode string
	// ArtifactRef records the pinned artifact scope when present.
	ArtifactRef string
	// Branch records the selected branch scope when present.
	Branch string
	// Snapshot records the pinned snapshot used for this query when non-zero.
	Snapshot int64
	// KeywordFields records the selected keyword predicates.
	KeywordFields []string
	// VectorField records the selected embedding field.
	VectorField string
	// Deduped records how many duplicate source hits were removed.
	Deduped int
}

// SearchResponse captures the merged results and debug payloads for a graph search.
type SearchResponse struct {
	// GraphRefs records the graph scope used to run the search.
	GraphRefs []string
	// Results contains the merged node hits.
	Results []SearchResult
	// Search records the request and merge metadata.
	Search SearchResponseMeta
	// Response carries the primary raw payload when one source or graph was queried.
	Response json.RawMessage
	// Responses carries raw payloads keyed by graph/source for debug inspection.
	Responses map[string]json.RawMessage
}

// ChatRequest captures a chat completion request.
type ChatRequest struct {
	ProviderRef string
	Model       string
	Prompt      string
	MaxTokens   int
	Temperature float64
	Timeout     time.Duration
	// Stream receives text deltas emitted by streaming-capable providers.
	Stream func(string)
	// Schema requests structured JSON output from supported providers when set.
	Schema *core.StructuredOutputSchema
}

// TUISettingsPatch captures partial TUI setting updates.
type TUISettingsPatch struct {
	// ShowHomeOnStartup controls whether the home modal opens automatically on launch.
	ShowHomeOnStartup *bool
	// ShowPrereqSetupOnStartup controls whether prereq setup prompts open on launch.
	ShowPrereqSetupOnStartup *bool
	// ShowPlannerProgress controls whether planner/tool progress rows are rendered in graph chat.
	ShowPlannerProgress *bool
	// ConfirmAutoPorts controls whether auto-selected ports require user confirmation.
	ConfirmAutoPorts *bool
}
