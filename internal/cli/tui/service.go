// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"fmt"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// Service bridges the TUI to the CLI runtime.
type Service interface {
	// Config returns the resolved configuration.
	Config() core.Config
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
	// ResolveRepoVersion loads branch-scoped version metadata for a GitHub source URL.
	ResolveRepoVersion(ctx context.Context, repoURL string, runID string, branch string) (RepoVersionOptions, error)
	// ResolveRepoCommits loads branch-scoped commit picker options for a GitHub source URL.
	ResolveRepoCommits(ctx context.Context, repoURL string, runID string, branch string, limit int) ([]RepoCommitOption, error)
	// RepoDeleteOptions returns selectable artifacts for the TUI delete flow.
	RepoDeleteOptions(ctx context.Context) ([]RepoDeleteOption, error)
	// RepoDeletePreview returns branch/index details for one artifact delete confirmation step.
	RepoDeletePreview(ctx context.Context, repoID string) (RepoDeletePreview, error)
	// DeleteRepoBranch removes one ingested branch lineage for an artifact.
	DeleteRepoBranch(ctx context.Context, repoID string, branch string) error
	// DeleteRepo removes all ingested data for one artifact across every branch lineage.
	DeleteRepo(ctx context.Context, repoID string) error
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
	Logs       LogBuffer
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
	SourceDir string
	SourceURL string
	Branch    string
	GraphRef  string
	Enrich    bool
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
	Logs      LogBuffer
	Done      <-chan error
}

// RepoVersionOptions capture version metadata for GitHub source ingest prompts.
type RepoVersionOptions struct {
	RunID          string
	LatestRelease  string
	LatestTag      string
	LatestSemver   string
	DefaultBranch  string
	Versioned      bool
	BranchOptions  []RepoBranchOption
	VersionOptions []RepoVersionOption
	// ModuleLatestOptions groups the latest semver tag per module prefix for batch selection.
	ModuleLatestOptions []RepoModuleLatestOption
	CommitOptions       []RepoCommitOption
}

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

// KnownGitHubRepoOption captures one known GitHub source input suggestion.
type KnownGitHubRepoOption struct {
	Input   string // Input is the source value populated when the picker row is selected.
	Display string // Display is the rendered suggestion label.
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

// SearchRequest captures chat retrieval requests.
type SearchRequest struct {
	GraphRefs []string
	Query     string
	Limit     int
}

// SearchResult captures a single search result.
type SearchResult struct {
	GraphRef    string
	NodeType    string
	ArtifactRef string
	FilePath    string
	BlockKind   string
	Summary     string
	Docstring   string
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
