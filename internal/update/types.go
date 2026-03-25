// Package update owns backend planning and execution support for ingested-source updates.
package update

import (
	"context"
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// ActionClass labels the effective work an update plan would perform.
type ActionClass string

const (
	// ActionNoOp reports a lineage or group that does not need any new work.
	ActionNoOp ActionClass = "no-op"
	// ActionMetadataRefresh reports a duplicate-commit lineage that only needs metadata refresh.
	ActionMetadataRefresh ActionClass = "metadata_refresh"
	// ActionStructuralUpdate reports a lineage that needs structural ingest work.
	ActionStructuralUpdate ActionClass = "structural_update"
	// ActionStructuralEmbeddingsUpdate reports a lineage that needs structural ingest plus embeddings work.
	ActionStructuralEmbeddingsUpdate ActionClass = "structural_embeddings_update"
	// ActionStructuralEnrichmentUpdate reports a lineage that needs structural plus full enrichment work.
	ActionStructuralEnrichmentUpdate ActionClass = "structural_enrichment_update"
	// ActionConfirmRequired reports a legacy lineage that needs explicit policy confirmation.
	ActionConfirmRequired ActionClass = "confirm_required"
	// ActionBlocked reports a lineage whose next target is unsafe or divergent.
	ActionBlocked ActionClass = "blocked"
)

// Actionable reports whether the action should execute work when not in dry-run mode.
func (c ActionClass) Actionable() bool {
	switch c {
	case ActionMetadataRefresh, ActionStructuralUpdate, ActionStructuralEmbeddingsUpdate, ActionStructuralEnrichmentUpdate:
		return true
	default:
		return false
	}
}

// PolicyResolution captures one stored or inferred lineage policy decision.
type PolicyResolution struct {
	Policy             *core.ArtifactUpdatePolicy // Policy carries the resolved policy when one can be determined safely.
	Stored             bool                       // Stored reports whether the resolved policy came from persisted metadata.
	ConfirmRequired    bool                       // ConfirmRequired reports whether the lineage needs explicit user confirmation before adoption.
	ConfirmationReason string                     // ConfirmationReason explains why policy adoption cannot be inferred safely.
}

// LineagePlan captures one candidate lineage plus its dry-run result.
type LineagePlan struct {
	Metadata       core.ArtifactMetadata      // Metadata holds the stored lineage metadata row.
	Resolution     PolicyResolution           // Resolution captures the stored or inferred policy decision.
	Policy         *core.ArtifactUpdatePolicy // Policy is the effective policy used for planning when available.
	RequestedRef   string                     // RequestedRef is the ref/tag/branch that the next update would request.
	TargetCommit   string                     // TargetCommit is the resolved commit for the requested ref.
	EnrichmentMode string                     // EnrichmentMode selects the inspect mode used during execution.
	ActionClass    ActionClass                // ActionClass labels the expected work class.
	Reason         string                     // Reason explains why the plan selected this action.
	Err            error                      // Err records an unsafe or failed planning result.
}

// ArtifactRefString returns the canonical artifact_ref for sorting and printing.
func (p LineagePlan) ArtifactRefString() string {
	return p.Metadata.ArtifactRef.String()
}

// ModeString returns the effective policy mode when available.
func (p LineagePlan) ModeString() string {
	if p.Policy == nil {
		return ""
	}
	return string(p.Policy.Mode)
}

// RepoBranchKey identifies one repo/branch update discovery group.
type RepoBranchKey struct {
	SourceIdentity string // SourceIdentity prefers source_id and otherwise stores a normalized source identity.
	SourceURL      string // SourceURL records the canonical source URL when known.
	TrackedBranch  string // TrackedBranch records the branch this group follows upstream.
}

// String returns a stable serialized key for selection maps and logs.
func (k RepoBranchKey) String() string {
	return strings.Join([]string{
		strings.TrimSpace(k.SourceIdentity),
		strings.TrimSpace(k.SourceURL),
		strings.TrimSpace(k.TrackedBranch),
	}, "|")
}

// DisplayLabel returns a compact user-facing repo/branch label.
func (k RepoBranchKey) DisplayLabel() string {
	base := displayRepoIdentity(k.SourceIdentity, k.SourceURL)
	if base == "" {
		base = "unknown-source"
	}
	branch := strings.TrimSpace(k.TrackedBranch)
	if branch == "" {
		return base
	}
	return base + "@" + branch
}

// RepoBranchPlan captures one repo/branch discovery row and its grouped lineage plans.
type RepoBranchPlan struct {
	Key                    RepoBranchKey // Key identifies the repo/branch group.
	Display                string        // Display is the compact user-facing repo/branch label.
	Mode                   string        // Mode summarizes the effective group mode, or "mixed" when members differ.
	ActionClass            ActionClass   // ActionClass summarizes the dominant state of the group.
	Reason                 string        // Reason summarizes the grouped state for the user.
	RequestedRef           string        // RequestedRef carries a shared requested ref when the group has exactly one.
	TargetCommit           string        // TargetCommit carries a shared target commit when the group has exactly one.
	Selectable             bool          // Selectable reports whether the group has actionable update work.
	PolicyArtifactRef      string        // PolicyArtifactRef identifies the single lineage that should receive in-screen policy edits when available.
	ActionableArtifactRefs []string      // ActionableArtifactRefs lists the concrete lineage refs that would execute for this group.
	Lineages               []LineagePlan // Lineages holds every grouped lineage plan after filtering.
}

// PlanFilter captures backend update-plan filtering.
type PlanFilter struct {
	Mode         string // Mode filters plans by effective update mode.
	OnlyOutdated bool   // OnlyOutdated keeps only groups with actionable work.
}

// Source describes one resolved repo source checkout used for planning.
type Source struct {
	RepoRoot   string           // RepoRoot is the absolute path to the repo checkout.
	SourceURL  string           // SourceURL is the canonical source URL when known.
	SourceID   string           // SourceID is the stable source identifier when known.
	ArtifactID string           // ArtifactID is the derived artifact identifier when known.
	Owner      string           // Owner is the remote source owner when known.
	Name       string           // Name is the remote source repo name when known.
	Cleanup    func(bool) error // Cleanup removes temporary state on success when non-nil.
}

// SourceRequest captures backend source-resolution inputs.
type SourceRequest struct {
	SourceDir string          // SourceDir is a local repo path when available.
	SourceURL string          // SourceURL is the remote source URL when cloning.
	RunID     string          // RunID scopes temp clone paths.
	TempDir   string          // TempDir overrides the base temp directory.
	Ctx       context.Context // Ctx carries cancellation for clone and temp repo setup.
}

// SourceResolver resolves one source checkout for update planning.
type SourceResolver func(SourceRequest) (Source, error)

// ReleaseResolver resolves the latest published release for one hosted source repo.
type ReleaseResolver func(ctx context.Context, owner string, name string) (string, error)

// StableTagResolver resolves the latest stable semver tag for one artifact identity.
type StableTagResolver func(ctx context.Context, repoRoot string, artifactID string) (string, error)

// CommitResolver resolves the concrete commit for one requested ref.
type CommitResolver func(ctx context.Context, repoRoot string, requestedRef string) (string, error)

// ServiceDependencies bundles required backend update service collaborators.
type ServiceDependencies struct {
	Storage             ports.StoragePort // Storage queries and persists artifact metadata.
	TempBase            string            // TempBase scopes temporary planning clones.
	ResolveSource       SourceResolver    // ResolveSource resolves one source checkout for planning.
	LatestRelease       ReleaseResolver   // LatestRelease resolves hosted-source release metadata.
	LatestStableTag     StableTagResolver // LatestStableTag resolves the latest stable semver tag for an artifact identity.
	ResolveTargetCommit CommitResolver    // ResolveTargetCommit resolves the concrete commit for one requested ref.
}

// Service owns backend update planning and grouped discovery.
type Service struct {
	storage             ports.StoragePort // storage queries and persists artifact metadata.
	tempBase            string            // tempBase scopes temporary planning clones.
	resolveSource       SourceResolver    // resolveSource resolves one source checkout for planning.
	latestRelease       ReleaseResolver   // latestRelease resolves hosted-source release metadata.
	latestStableTag     StableTagResolver // latestStableTag resolves stable semver tags for one artifact identity.
	resolveTargetCommit CommitResolver    // resolveTargetCommit resolves the concrete commit for one requested ref.
}

// NewService constructs a backend update service with required collaborators.
func NewService(deps ServiceDependencies) (*Service, error) {
	if deps.ResolveSource == nil {
		return nil, fmt.Errorf("update source resolver is nil")
	}
	if deps.LatestStableTag == nil {
		return nil, fmt.Errorf("update stable-tag resolver is nil")
	}
	if deps.ResolveTargetCommit == nil {
		return nil, fmt.Errorf("update commit resolver is nil")
	}
	return &Service{
		storage:             deps.Storage,
		tempBase:            strings.TrimSpace(deps.TempBase),
		resolveSource:       deps.ResolveSource,
		latestRelease:       deps.LatestRelease,
		latestStableTag:     deps.LatestStableTag,
		resolveTargetCommit: deps.ResolveTargetCommit,
	}, nil
}
